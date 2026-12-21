# Per-assistant `libri-gateway` daemon, nginx reverse-proxy routes, gateway
# CLI wrapper, system account, and state directory.
{ inputs, ... }:
{
  flake.nixosModules.libri =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets)
        listToAttrs
        mapAttrsToList
        nameValuePair
        optionalAttrs
        ;
      inherit (lib.lists)
        concatMap
        optionals
        singleton
        ;
      inherit (lib.modules) mkMerge;
      inherit (lib.strings)
        concatStringsSep
        escapeShellArg
        escapeShellArgs
        ;
      inherit (lib.ship) fences;

      common = import ./common.nix {
        inherit
          config
          inputs
          lib
          pkgs
          ;
      };
      inherit (common)
        assistantInfo
        enabledAssistants
        gatewayWeb
        proxyExtra
        seat
        ;

      mkGateway =
        name: assistant:
        let
          info = assistantInfo assistant;
          inherit (info)
            addonSocket
            coreUnit
            gatewayEnvironment
            gatewayUnit
            gw
            gwProxySocket
            gwState
            gwToken
            prefix
            servedAddons
            ;

          gatewayServe = escapeShellArgs (
            [
              "${seat.libriBuild}/bin/libri-gateway"
              "serve"
              "--listen"
              gw.listen
              "--web-dir"
              gatewayWeb
              "--proxy-socket"
              gwProxySocket
              "--proxy-uid"
              (toString config.ids.uids.nginx)
            ]
            # Layer 2 beside the tailnet: paired devices reach the gateway over
            # Iroh QUIC through n0's public relays.
            ++ optionals gw.iroh (singleton "--iroh")
            ++ (
              servedAddons
              |> concatMap (addonName: [
                "--addon"
                "${addonName}=${addonSocket addonName}"
              ])
            )
            ++ optionals (gw.tailnetOwners != [ ] || gw.tailnetOwnersEnvFile != null) (
              singleton "--tailnet-whois"
              ++ (
                gw.tailnetOwners
                |> concatMap (owner: [
                  "--tailnet-owner"
                  owner
                ])
              )
            )
          );

          gatewayCommand = pkgs.writeShellScriptBin gatewayUnit (
            (
              [
                ''if [ "$(${pkgs.coreutils}/bin/id -un)" != ${gw.user} ]; then''
                ''exec /run/wrappers/bin/sudo -u ${gw.user} -- "$0" "$@"''
                "fi"
              ]
              ++ (
                gatewayEnvironment
                |> mapAttrsToList (variable: value: "export ${variable}=\${${variable}:-${escapeShellArg value}}")
              )
              ++ singleton "exec ${seat.libriBuild}/bin/libri-gateway \"$@\""
            )
            |> concatStringsSep "\n"
          );
        in
        {
          users.groups = optionalAttrs gw.enable {
            ${gw.group} = optionalAttrs (gw.gid != null) { inherit (gw) gid; };
          };

          users.users = optionalAttrs gw.enable {
            ${gw.user} = {
              isSystemUser = true;
              inherit (gw) group;
              home = gwState;
            }
            // optionalAttrs (gw.uid != null) { inherit (gw) uid; };
            nginx.extraGroups = singleton gw.group;
          };

          environment.systemPackages = optionals gw.enable (singleton gatewayCommand);

          shipProxy.routes = optionalAttrs gw.enable (
            singleton gw.subdomain ++ gw.aliases
            |> map (
              subdomain:
              nameValuePair (if subdomain == gw.subdomain then gatewayUnit else "${gatewayUnit}-${subdomain}") {
                inherit subdomain;
                inherit (gw) port;
                upstream = "http://unix:${gwProxySocket}";
                inherit proxyExtra;
              }
            )
            |> listToAttrs
          );

          systemd.tmpfiles.settings = optionalAttrs gw.enable {
            ${gatewayUnit}.${gwState}.d = {
              user = gw.user;
              group = gw.group;
              mode = "0700";
            };
          };

          systemd.services = optionalAttrs gw.enable {
            ${gatewayUnit} = {
              description =
                if prefix == "libri" then
                  "Libri gateway: the core's /v1 for paired devices and the web view"
                else
                  "Libri gateway for ${name}: /v1 for paired devices and the web view";
              wantedBy = singleton "multi-user.target";
              after =
                singleton "${coreUnit}.service"
                ++ map (addonName: "${prefix}-addon-${addonName}.service") servedAddons;
              wants =
                singleton "${coreUnit}.service"
                ++ map (addonName: "${prefix}-addon-${addonName}.service") servedAddons;
              unitConfig = {
                ConditionFileIsExecutable = "${seat.libriBuild}/bin/libri-gateway";
                ConditionPathExists = [
                  gwToken
                  "${gatewayWeb}/index.html"
                ];
              };
              # Passing LIBRI_GATEWAY_ASSISTANT_NAME via environment (rather
              # than --assistant-name on ExecStart) keeps switcharoo safe if
              # the live libri-gateway binary predates --assistant-name.
              environment =
                gatewayEnvironment
                // optionalAttrs (gw.assistantName != null) {
                  LIBRI_GATEWAY_ASSISTANT_NAME = gw.assistantName;
                }
                // optionalAttrs (gw.uiMode == "simple") {
                  LIBRI_GATEWAY_UI_MODE = "simple";
                }
                // optionalAttrs (gw.desktopVncSocket != null) {
                  LIBRI_GATEWAY_DESKTOP_VNC_SOCKET = gw.desktopVncSocket;
                };
              serviceConfig =
                lib.ship.hardened.tenant
                // optionalAttrs (gw.tailnetOwnersEnvFile != null) {
                  EnvironmentFile = gw.tailnetOwnersEnvFile;
                }
                // {
                  User = gw.user;
                  Group = gw.group;
                  SupplementaryGroups = singleton assistant.clientsGroup;
                  # The proxy's SO_PEERCRED must carry nginx's real UID for
                  # --proxy-uid to match.
                  PrivateUsers = false;
                  StateDirectory = "${prefix}-gateway";
                  StateDirectoryMode = "0700";
                  RuntimeDirectory = "${prefix}-gateway";
                  RuntimeDirectoryMode = "0750";
                  ExecStart = gatewayServe;
                  # The core's socket, tailscaled's LocalAPI, the proxy and add-on
                  # sockets, and netlink, by which Iroh follows the host's
                  # interfaces.
                  RestrictAddressFamilies = [
                    "AF_UNIX"
                    "AF_NETLINK"
                    "AF_INET"
                    "AF_INET6"
                  ];
                  # Iroh's QUIC binds UDP; any UDP port, since Iroh picks its own.
                  SocketBindAllow = [
                    "tcp:${toString gw.port}"
                    "udp"
                  ];
                  # The proxy and the tailnet in, and the internet out for pushes;
                  # not the LAN or the seat's loopback addresses.
                  IPAddressAllow = fences.loopback ++ singleton fences.tailnet;
                  IPAddressDeny = fences.internetOnlyDeny ++ singleton "127.0.0.0/8";
                  Restart = "always";
                  RestartSec = 10;
                };
            };
          };
        };

      built = enabledAssistants |> mapAttrsToList mkGateway;
    in
    {
      users.groups = mkMerge (built |> map (a: a.users.groups));
      users.users = mkMerge (built |> map (a: a.users.users));
      environment.systemPackages = concatMap (a: a.environment.systemPackages) built;
      shipProxy.routes = mkMerge (built |> map (a: a.shipProxy.routes));
      systemd.tmpfiles.settings = mkMerge (built |> map (a: a.systemd.tmpfiles.settings));
      systemd.services = mkMerge (built |> map (a: a.systemd.services));
    };
}
