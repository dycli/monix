# Per-assistant `libri-core` daemon, deployment `libri.toml` (harnesses and MCP
# wiring), assistant system accounts, wrapped CLI commands, and runtime dirs.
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
        attrNames
        listToAttrs
        mapAttrs
        mapAttrsToList
        nameValuePair
        optionalAttrs
        ;
      inherit (lib.lists)
        optionals
        singleton
        toList
        ;
      inherit (lib.meta) getExe getExe';
      inherit (lib.modules) mkForce mkIf mkMerge;
      inherit (lib.strings)
        concatStringsSep
        escapeShellArg
        hasPrefix
        removePrefix
        ;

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
        core
        enabledAssistants
        seat
        seatCommand
        yeomanImageMcp
        ;

      tomlFormat = pkgs.formats.toml { };

      # The seat's MCP servers (minus acta, which is wired on its own), plus
      # hob and money when enabled on the host. Only an assistant with
      # `core.includeSeatMcp = true` (Bridge) receives these.
      moneyMcp = optionalAttrs (config.systemd.services ? money) {
        money = {
          type = "http";
          url = "http://127.0.0.1:${toString config.money.mcpPort}/mcp";
        };
      };
      newsMcp = optionalAttrs (config.systemd.services ? news) {
        news = {
          type = "http";
          url = "http://127.0.0.1:${toString config.news.mcpPort}/mcp";
        };
      };
      learnMcp = optionalAttrs (config.systemd.services ? learn) {
        learn = {
          type = "http";
          url = "http://127.0.0.1:${toString config.learn.mcpPort}/mcp";
        };
      };
      grokbotMcp = optionalAttrs (config.systemd.services ? bridge-mcp) {
        grokbot = {
          type = "http";
          url = "http://127.0.0.1:${toString config.bridgeMcp.localMcpPort}/mcp";
        };
      };
      stoaMcp = {
        stoa = {
          command = [
            "/home/${seat.user}/.local/state/tern/remote-bin/stoa"
            "mcp"
          ];
          env = {
            STOA_STATE_DIR = "/home/${seat.user}/.local/state/stoa";
          };
        };
      };
      chuteMcp = optionalAttrs (config.services ? chute && config.services.chute.enable) {
        chute = {
          command = [
            (getExe config.services.chute.package)
            "mcp"
          ];
          env = {
            CHUTE_URL = "http://127.0.0.1:${toString config.services.chute.port}";
            CHUTE_TOKEN_FILE = config.services.chute.tokenFile;
            CHUTE_DEVICE = "bridge-mcp";
          };
        };
      };
      parasailMcp =
        optionalAttrs
          (
            config.services ? parasail
            && config.services.parasail.enable
            && config.services.parasail.bridgeHeadlessMcp
          )
          {
            parasail = {
              command = [
                (getExe config.services.parasail.package)
                "mcp"
              ];
              env = {
                PARASAIL_MODE = "autonomous";
                WAYLAND_DISPLAY = "wayland-1";
                SWAYSOCK = "/run/user/${toString seat.uid}/sway-ipc.sock";
                XDG_RUNTIME_DIR = "/run/user/${toString seat.uid}";
              }
              // optionalAttrs (config.services.parasail.geminiKeyFile != null) {
                GEMINI_API_KEY_FILE = config.services.parasail.geminiKeyFile;
              };
            };
          };
      seatServers =
        removeAttrs config.seat.mcpServers (singleton "acta")
        // optionalAttrs (config.services ? hob && config.services.hob.enable) {
          hob = {
            type = "http";
            url = "http://127.0.0.1:${toString config.services.hob.port}/mcp";
          };
        }
        // moneyMcp
        // newsMcp
        // learnMcp
        // grokbotMcp;
      seatCoreServers =
        (
          seatServers
          |> mapAttrs (
            _: server:
            if server ? url then
              { inherit (server) url; } // optionalAttrs (server ? headers) { inherit (server) headers; }
            else
              {
                command = singleton server.command ++ server.args or [ ];
              }
              // optionalAttrs (server ? env) { inherit (server) env; }
          )
        )
        // {
          acta = {
            command = [
              (getExe config.services.acta.finalPackage)
              "mcp"
            ];
            env = {
              LIBRI_SOCKET.session = "socket";
              LIBRI_TOKEN.session = "token";
              LIBRI_SESSION.session = "id";
            };
          };
        }
        // stoaMcp
        // chuteMcp
        // parasailMcp;

      mkCore =
        _: assistant:
        let
          info = assistantInfo assistant;
          inherit (info)
            addonEnvironment
            connectCfg
            coreUnit
            enabledStdAddons
            prefix
            wikiCfg
            yeomanImageCfg
            ;

          renderedHarnesses =
            assistant.core.harnesses
            |> mapAttrs (
              _: h:
              optionalAttrs (h.child_mode != null) { inherit (h) child_mode; }
              // optionalAttrs (h.tools != null) { inherit (h) tools; }
              // optionalAttrs (h.strict_mcp != null) { inherit (h) strict_mcp; }
              // optionalAttrs (h.acp != [ ]) { inherit (h) acp; }
            );

          connectMcpServers =
            if connectCfg.enable then
              connectCfg.servers
              |> map (
                serverName:
                nameValuePair serverName {
                  command = [
                    (addonBinary "connect")
                    "serve"
                    serverName
                  ];
                  env = addonEnvironment "connect" // {
                    LIBRI_ASK = "core";
                    LIBRI_SOCKET.session = "socket";
                    LIBRI_TOKEN.session = "token";
                    LIBRI_SESSION.session = "id";
                  };
                }
              )
              |> listToAttrs
            else
              { };

          wikiMcpServer = optionalAttrs (wikiCfg.enable && wikiCfg.dir != null) {
            wiki.command = [
              "${seat.libriBuild}/bin/wiki"
              "serve"
              wikiCfg.dir
            ]
            ++ optionals wikiCfg.readOnly (singleton "--read-only");
          };

          yeomanImageMcpServer = optionalAttrs (yeomanImageCfg.enable && yeomanImageCfg.dir != null) {
            image.command = [
              (getExe yeomanImageMcp)
              yeomanImageCfg.dir
            ];
          };

          stdAddonMcpServers =
            enabledStdAddons
            |> mapAttrs (
              addonName: _:
              {
                command = singleton (addonBinary addonName);
              }
              // optionalAttrs (addonEnvironment addonName != { }) { env = addonEnvironment addonName; }
            );

          coreSetup = tomlFormat.generate "${coreUnit}.toml" (
            optionalAttrs assistant.core.locked { locked = true; }
            // {
              clients = {
                mode = "0660";
                group = assistant.clientsGroup;
              };
            }
            // optionalAttrs (renderedHarnesses != { }) { harness = renderedHarnesses; }
            // {
              mcp =
                optionalAttrs assistant.core.includeSeatMcp seatCoreServers
                // wikiMcpServer
                // yeomanImageMcpServer
                // connectMcpServers
                // stdAddonMcpServers
                // assistant.core.mcpServers;
            }
          );

          coreEnvironment = {
            LIBRI_RUNTIME_DIR = assistant.runtimeDir;
            LIBRI_DATA_DIR = assistant.dataDir;
          }
          // optionalAttrs (assistant.systemConfigDir != "/etc/libri-core") {
            LIBRI_SYSTEM_CONFIG_DIR = assistant.systemConfigDir;
          }
          // optionalAttrs (assistant.configDir != null) {
            LIBRI_CONFIG_DIR = assistant.configDir;
          };

          credLines =
            assistant.core.envCredentials
            |> mapAttrsToList (
              var: cred: ''
                ${var}=$(< "$CREDENTIALS_DIRECTORY/${cred.credentialName}") || exit 1
                export ${var}
              ''
            )
            |> concatStringsSep "";

          authHeaderLines =
            assistant.core.authHeaderFiles
            |> mapAttrsToList (
              fileName: cred: ''
                (umask 077 && printf '%s%s\n' ${escapeShellArg cred.prefix} "$(${getExe' pkgs.coreutils "tr"} -d '\r\n' < "$CREDENTIALS_DIRECTORY/${cred.credentialName}")" > ${escapeShellArg "${assistant.runtimeDir}/${fileName}"}) || exit 1
              ''
            )
            |> concatStringsSep "";

          startCore = pkgs.writeShellScript "start-${coreUnit}" ''
            ${credLines}${authHeaderLines}exec ${core} --runtime-dir ${escapeShellArg assistant.runtimeDir} --data-dir "$STATE_DIRECTORY" daemon --no-holder-scope
          '';

          loadCredentials =
            (assistant.core.envCredentials |> mapAttrsToList (_: cred: "${cred.credentialName}:${cred.path}"))
            ++ (
              assistant.core.authHeaderFiles |> mapAttrsToList (_: cred: "${cred.credentialName}:${cred.path}")
            )
            ++ assistant.core.extraLoadCredentials;

          coreCliName = if prefix == "libri" then "libri" else "${prefix}-core";
          addonCliName =
            addonName: if prefix == "libri" then "libri-${addonName}" else "${prefix}-${addonName}";
          cliAddons = attrNames enabledStdAddons ++ optionals connectCfg.enable (singleton "connect");
          coreCommands = [
            (seatCommand coreCliName coreEnvironment core)
          ]
          ++ (
            cliAddons
            |> map (
              addonName: seatCommand (addonCliName addonName) (addonEnvironment addonName) (addonBinary addonName)
            )
          );

          etcRelPath = "${removePrefix "/etc/" assistant.systemConfigDir}/libri.toml";
          stateDirRel = removePrefix "/var/lib/" assistant.dataDir;

          coreExtraServiceConfig =
            assistant.core.extraServiceConfig
            // optionalAttrs ((assistant.core.extraServiceConfig.ProtectSystem or null) != null) {
              ReadWritePaths =
                toList (assistant.core.extraServiceConfig.ReadWritePaths or [ ]) ++ singleton assistant.runtimeDir;
            };

          rootOwnedConfigDir = assistant.configDir != null && !(hasPrefix "/etc/" assistant.configDir);

          assistantUserAttrs =
            optionalAttrs assistant.createUser (
              {
                isSystemUser = true;
                inherit (assistant) group;
                home = assistant.userHome;
              }
              // optionalAttrs (assistant.uid != null) { inherit (assistant) uid; }
            )
            // optionalAttrs assistant.installUserCommands {
              packages = coreCommands;
            };
        in
        {
          users.groups = {
            ${assistant.clientsGroup} = { };
          }
          // optionalAttrs assistant.createUser {
            ${assistant.group} = optionalAttrs (assistant.gid != null) { inherit (assistant) gid; };
          };

          users.users =
            optionalAttrs (assistantUserAttrs != { }) {
              ${assistant.user} = assistantUserAttrs;
            }
            // optionalAttrs (prefix == "libri" && config.primaryUser != assistant.user) {
              ${config.primaryUser}.packages = singleton (
                pkgs.writeShellScriptBin "libri" ''
                  export LIBRI_SYSTEM_CONFIG_DIR="''${LIBRI_SYSTEM_CONFIG_DIR:-''${XDG_CONFIG_HOME:-$HOME/.config}/libri-core/system}"
                  exec ${core} "$@"
                ''
              );
            };

          environment.etc.${etcRelPath}.source = coreSetup;
          environment.sessionVariables = mkIf assistant.setSessionVariables coreEnvironment;

          systemd.tmpfiles.settings =
            optionalAttrs rootOwnedConfigDir {
              "${prefix}-config".${assistant.configDir}.d = {
                user = "root";
                group = assistant.group;
                mode = "0750";
              };
            }
            // {
              # Managed by tmpfiles rather than RuntimeDirectory=: systemd
              # recursively chowns RuntimeDirectory (including client.sock) back
              # to User:Group before spawning ExecStartPost whenever the dir's
              # group differs from Group=.
              "${coreUnit}-runtime".${assistant.runtimeDir}.d = {
                inherit (assistant) user;
                group = assistant.clientsGroup;
                mode = "0710";
              };
            };

          systemd.services.${coreUnit} = {
            inherit (assistant) description;
            wantedBy = singleton "multi-user.target";
            restartIfChanged = false;
            unitConfig.ConditionFileIsExecutable = core;
            environment =
              optionalAttrs (assistant.core.path != null) { PATH = mkForce assistant.core.path; }
              // optionalAttrs (assistant.systemConfigDir != "/etc/libri-core") {
                LIBRI_SYSTEM_CONFIG_DIR = assistant.systemConfigDir;
              }
              // optionalAttrs (assistant.configDir != null) {
                LIBRI_CONFIG_DIR = assistant.configDir;
              }
              // assistant.core.extraEnv;
            serviceConfig = {
              User = assistant.user;
              Group = assistant.group;
              WorkingDirectory = assistant.home;
              SupplementaryGroups =
                assistant.core.supplementaryGroups
                ++ optionals yeomanImageCfg.enable (singleton "yeoman-image")
                ++ singleton assistant.clientsGroup;
              StateDirectory = stateDirRel;
              StateDirectoryMode = "0700";
              # Keep the holders in this cgroup and stop only the daemon when enabled.
              KillMode = if assistant.core.keepHoldersAcrossRestart then "process" else "control-group";
              ExecStart = startCore;
              ExecStartPost = "${getExe pkgs.curl} --fail --silent --output /dev/null --retry 12 --retry-all-errors --retry-delay 1 --max-time 1 --unix-socket ${assistant.socketPath} http://localhost/v1/host";
              Type = "exec";
              TimeoutStartSec = 20;
              Restart = "always";
              RestartSec = 10;
              LimitCORE = 0;
            }
            // optionalAttrs (loadCredentials != [ ]) { LoadCredential = loadCredentials; }
            // coreExtraServiceConfig;
          };
        };

      built = enabledAssistants |> mapAttrsToList mkCore;
    in
    {
      users.users = mkMerge (built |> map (a: a.users.users));
      users.groups = mkMerge (built |> map (a: a.users.groups));
      environment.etc = mkMerge (built |> map (a: a.environment.etc));
      environment.sessionVariables = mkMerge (built |> map (a: a.environment.sessionVariables));
      systemd.tmpfiles.settings = mkMerge (built |> map (a: a.systemd.tmpfiles.settings));
      systemd.services = mkMerge (built |> map (a: a.systemd.services));
    };
}
