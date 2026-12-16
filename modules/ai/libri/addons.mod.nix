# Per-assistant HTTP add-on daemons, inbound A2A receiver, OAuth renewal timer,
# and add-on state directories.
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
        unique
        ;
      inherit (lib.modules) mkMerge;
      inherit (lib.strings) escapeShellArgs hasPrefix;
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
        addonBinary
        assistantInfo
        enabledAssistants
        fence
        ;

      mkAddons =
        name: assistant:
        let
          info = assistantInfo assistant;
          inherit (info)
            a2aCfg
            a2aListen
            a2aName
            a2aPort
            a2aServe
            addonCallsOut
            addonCredentials
            addonEnvironment
            addonSocket
            addonStores
            connectCfg
            connectDir
            coreUnit
            gatewayUnit
            gw
            prefix
            servedAddons
            speechLocal
            wikiCfg
            ;

          addonUnits =
            servedAddons
            |> map (
              addonName:
              nameValuePair "${prefix}-addon-${addonName}" {
                description = "${
                  if prefix == "libri" then "Libri's" else "${prefix}'s"
                } ${addonName} add-on, served to the gateway over HTTP";
                wantedBy = singleton "multi-user.target";
                after = optionals (addonName == "speech" && assistant.addons.speech.hexSocket != null) (
                  singleton "hex-speech-proxy.service"
                );
                before = singleton "${gatewayUnit}.service";
                unitConfig = {
                  ConditionFileIsExecutable = addonBinary addonName;
                }
                // optionalAttrs (addonCredentials addonName != [ ]) {
                  ConditionPathExists = addonCredentials addonName;
                };
                # Keep warm-on-start and idle-unload overrides on the shared
                # HTTP daemon only, never on per-session stdio MCP subprocesses.
                environment =
                  addonEnvironment addonName
                  // optionalAttrs (addonName == "speech" && assistant.addons.speech.idleUnloadSecs != null) {
                    LIBRI_SPEECH_IDLE_UNLOAD_SECS = toString assistant.addons.speech.idleUnloadSecs;
                  }
                  // optionalAttrs (addonName == "speech" && assistant.addons.speech.warmOnStart) {
                    LIBRI_SPEECH_WARM_ON_START = "true";
                  };
                path = optionals (addonName == "desktop") [
                  pkgs.sway
                  pkgs.grim
                  pkgs.wtype
                ];
                serviceConfig =
                  lib.ship.hardened.tenant
                  // {
                    User = assistant.user;
                    # The gateway's group reaches the 0660 socket; no one else does.
                    Group = gw.group;
                    # SO_PEERCRED must carry the gateway's real UID for --peer-uid.
                    PrivateUsers = false;
                    RuntimeDirectory = "${prefix}-addons/${addonName}";
                    RuntimeDirectoryMode = "0750";
                    ReadWritePaths = addonStores addonName;
                    ExecStart = escapeShellArgs [
                      (addonBinary addonName)
                      "serve"
                      "--http-socket"
                      (addonSocket addonName)
                      "--peer-uid"
                      (toString gw.uid)
                    ];
                    RestrictAddressFamilies = [
                      "AF_UNIX"
                    ]
                    ++ optionals (addonCallsOut addonName) [
                      "AF_INET"
                      "AF_INET6"
                    ];
                    IPAddressAllow = optionals (addonCallsOut addonName) [
                      "127.0.0.53/32"
                      "127.0.0.54/32"
                    ];
                    IPAddressDeny = if addonCallsOut addonName then fences.internetOnlyDeny else "any";
                    # ONNX Runtime reads /proc/cpuinfo to size its threads to the
                    # host's cores; the tenant default hides it.
                    ProcSubset =
                      if addonName == "speech" && speechLocal then "all" else lib.ship.hardened.tenant.ProcSubset;
                    Restart = "always";
                    RestartSec = 10;
                  }
                  // optionalAttrs (addonName == "speech" && assistant.addons.speech.hexSocketGroup != null) {
                    SupplementaryGroups = singleton assistant.addons.speech.hexSocketGroup;
                  };
              }
            )
            |> listToAttrs;

          extraStateStores =
            optionals (wikiCfg.enable && wikiCfg.dir != null && hasPrefix "${assistant.dataDir}/" wikiCfg.dir) (
              singleton wikiCfg.dir
            )
            ++ optionals (
              assistant.addons.computer.enable && assistant.addons.computer.environment ? LIBRI_OUTBOX_DIR
            ) (singleton assistant.addons.computer.environment.LIBRI_OUTBOX_DIR);
        in
        {
          systemd.tmpfiles.settings =
            optionalAttrs ((gw.enable && servedAddons != [ ]) || extraStateStores != [ ])
              {
                "${prefix}-addons" =
                  (
                    singleton assistant.dataDir
                    ++ optionals gw.enable (servedAddons |> concatMap addonStores)
                    ++ extraStateStores
                  )
                  |> unique
                  |> map (
                    store:
                    nameValuePair store {
                      d = {
                        inherit (assistant) user group;
                        mode = "0700";
                      };
                    }
                  )
                  |> listToAttrs;
              };

          systemd.timers =
            optionalAttrs (connectCfg.enable && connectCfg.renew.enable && connectDir != null)
              {
                "${prefix}-connect-renew" = {
                  description = "Periodically renew ${prefix} OAuth connections";
                  wantedBy = singleton "timers.target";
                  timerConfig = {
                    OnBootSec = "2min";
                    OnUnitActiveSec = connectCfg.renew.interval;
                    RandomizedDelaySec = "30s";
                    Persistent = true;
                  };
                };
              };

          systemd.services =
            optionalAttrs gw.enable addonUnits
            // optionalAttrs a2aServe {
              "${prefix}-addon-a2a" = {
                description =
                  if prefix == "libri" then
                    "Libri's inbound A2A peer receiver"
                  else
                    "${name}'s inbound A2A peer receiver";
                wantedBy = singleton "multi-user.target";
                after = singleton "${coreUnit}.service";
                wants = singleton "${coreUnit}.service";
                unitConfig = {
                  ConditionFileIsExecutable = addonBinary "a2a";
                  ConditionPathExists = [
                    a2aCfg.peersFile
                    a2aCfg.tokenFile
                  ];
                };
                serviceConfig = lib.ship.hardened.tenant // {
                  User = assistant.user;
                  Group = assistant.group;
                  SupplementaryGroups = singleton assistant.clientsGroup;
                  PrivateUsers = false;
                  ExecStart = escapeShellArgs (
                    [
                      (addonBinary "a2a")
                      "serve"
                      "--listen"
                      a2aListen
                      "--peers-file"
                      a2aCfg.peersFile
                      "--core-socket"
                      assistant.clientSocketPath
                      "--core-token-file"
                      a2aCfg.tokenFile
                    ]
                    ++ optionals (a2aCfg.session != null) [
                      "--session"
                      a2aCfg.session
                    ]
                    ++ optionals (a2aName != null) [
                      "--name"
                      a2aName
                    ]
                    ++ optionals (a2aCfg.person != null) [
                      "--person"
                      a2aCfg.person
                    ]
                  );
                  RestrictAddressFamilies = [
                    "AF_UNIX"
                    "AF_INET"
                    "AF_INET6"
                  ];
                  SocketBindAllow = "tcp:${a2aPort}";
                  IPAddressAllow = fences.loopback;
                  IPAddressDeny = "any";
                  Restart = "always";
                  RestartSec = 10;
                };
              };
            }
            // optionalAttrs (connectCfg.enable && connectCfg.renew.enable && connectDir != null) {
              "${prefix}-connect-renew" = {
                description = "Renew ${prefix} OAuth connections";
                unitConfig = {
                  ConditionFileIsExecutable = addonBinary "connect";
                  ConditionPathExists = connectDir;
                };
                environment = addonEnvironment "connect";
                serviceConfig =
                  lib.ship.hardened.tenant
                  // fence
                  // {
                    Type = "oneshot";
                    User = assistant.user;
                    Group = assistant.group;
                    RestrictAddressFamilies = [
                      "AF_UNIX"
                      "AF_INET"
                      "AF_INET6"
                    ];
                    ReadWritePaths = singleton connectDir;
                    ExecStart = escapeShellArgs [
                      (addonBinary "connect")
                      "renew"
                    ];
                    TimeoutStartSec = 60;
                  };
              };
            };
        };

      built = enabledAssistants |> mapAttrsToList mkAddons;
    in
    {
      systemd.tmpfiles.settings = mkMerge (built |> map (a: a.systemd.tmpfiles.settings));
      systemd.timers = mkMerge (built |> map (a: a.systemd.timers));
      systemd.services = mkMerge (built |> map (a: a.systemd.services));
    };
}
