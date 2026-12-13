# Personal distraction-free learning studio at https://learn.<domain> (tailnet
# only): structured tracks/courses/items in SQLite (/var/lib/learn), sandboxed
# local code execution (OpenJDK 21, Python, Bash), live Libri Tutor session
# sync over client.sock, and a loopback MCP door (`mcpPort`) for Tutor agency.
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.learn;
  flake.nixosModules.learn =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) removeAttrs;
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe getExe';
      inherit (lib.options) mkOption;
      inherit (lib.strings) escapeShellArg;
      inherit (lib) types;
      inherit (lib.ship) fences topology;

      cfg = config.learn;
      port = 8994;
      learn = lib.ship.rustTool pkgs { src = ./learn; };
      core = "${topology.seat.libriBuild}/bin/libri-core";
    in
    {
      options.learn = {
        mcpPort = mkOption {
          type = types.port;
          default = 8995;
          readOnly = true;
          description = "Loopback port of the assistants' MCP door, at /mcp.";
        };
        tokenFile = mkOption {
          type = types.str;
          default = "/var/lib/learn/libri.token";
          readOnly = true;
          description = "Libri core credential minted by libri-bootstrap for live Tutor sync.";
        };
      };

      config = {
        shipProxy.routes.learn = {
          inherit port;
          proxyExtra = ''
            proxy_buffering off;
            proxy_read_timeout 3600s;
          '';
        };

        users.users.learn = {
          isSystemUser = true;
          group = "learn";
        };
        users.groups.learn.members = singleton topology.seat.user;

        systemd.services.learn-bootstrap = {
          description = "Mint Libri core credential for learn.su.is";
          wantedBy = singleton "multi-user.target";
          after = singleton "libri-core.service";
          wants = singleton "libri-core.service";
          before = singleton "learn.service";
          unitConfig = {
            ConditionFileIsExecutable = core;
            ConditionPathExists = "!${cfg.tokenFile}";
          };
          serviceConfig = {
            Type = "oneshot";
            RemainAfterExit = true;
          };
          script = ''
            set -euo pipefail
            run_core() {
              ${getExe' pkgs.util-linux "runuser"} -u ${escapeShellArg topology.seat.user} -- \
                ${core} --runtime-dir /run/libri-core --data-dir /var/lib/libri-core "$@"
            }
            if [ -s ${escapeShellArg cfg.tokenFile} ]; then
              exit 0
            fi
            ${getExe' pkgs.coreutils "install"} -d -m 0750 -o learn -g learn /var/lib/learn
            run_core credential revoke learn >/dev/null 2>&1 || true
            token=$(run_core --json credential add learn --scope read,operate --reach all | ${getExe pkgs.jq} -er .token)
            tmp=$(${getExe' pkgs.coreutils "mktemp"} /var/lib/learn/.libri.token.XXXXXX)
            umask 077
            printf '%s\n' "$token" > "$tmp"
            ${getExe' pkgs.coreutils "chown"} learn:learn "$tmp"
            ${getExe' pkgs.coreutils "chmod"} 0600 "$tmp"
            ${getExe' pkgs.coreutils "mv"} -f "$tmp" ${escapeShellArg cfg.tokenFile}
          '';
        };

        systemd.services.learn = {
          description = "Personal learning studio and sandboxed code runner";
          wantedBy = singleton "multi-user.target";
          after = [
            "network-online.target"
            "libri-core.service"
            "learn-bootstrap.service"
          ];
          wants = [
            "network-online.target"
            "learn-bootstrap.service"
          ];
          path = [
            pkgs.jdk21_headless
            pkgs.python3
            pkgs.bash
            pkgs.coreutils
          ];
          environment = {
            LEARN_LISTEN = "127.0.0.1:${toString port}";
            LEARN_MCP_LISTEN = "127.0.0.1:${toString cfg.mcpPort}";
            LEARN_STATE = "%S/learn";
            LEARN_LIBRI_SOCKET = "/run/libri-core/client.sock";
            LEARN_LIBRI_TOKEN_FILE = cfg.tokenFile;
          };
          serviceConfig =
            removeAttrs lib.ship.hardened.tenant [
              "PrivateUsers"
              "UMask"
            ]
            // {
              User = "learn";
              Group = "learn";
              SupplementaryGroups = singleton "libri-clients";
              StateDirectory = "learn";
              StateDirectoryMode = "0750";
              UMask = "0027";
              ExecStart = getExe learn;
              Restart = "on-failure";
              RestrictAddressFamilies = [
                "AF_UNIX"
                "AF_INET"
                "AF_INET6"
              ];
              SocketBindDeny = "any";
              SocketBindAllow = [
                "tcp:${toString port}"
                "tcp:${toString cfg.mcpPort}"
              ];
              # Loopback only (nginx + MCP); compiled student code has zero egress.
              IPAddressAllow = fences.loopback;
              IPAddressDeny = "any";
            };
        };
      };
    };
}
