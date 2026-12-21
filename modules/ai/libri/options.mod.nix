# Libri on Water: option schema and cross-assistant isolation assertions for
# `libri.assistants.<name>`. Each enabled assistant runs its own core daemon,
# gateway, and add-ons on the shared release links at `seat.libriBuild` and
# `seat.libriAddonsBuild`, which `deploy_libri.sh` moves on release so a Libri
# change needs no switch here.
#
# Each assistant keeps every word of its prompts on disk in its person layer
# (`~/.config/libri-core/AGENTS.md` or `configDir`), never in monix.
{ inputs, self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.libri;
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
        attrValues
        genAttrs
        mapAttrsToList
        recursiveUpdate
        ;
      inherit (lib.lists)
        any
        concatMap
        filter
        ;
      inherit (lib.options) mkOption;
      inherit (lib.strings) hasPrefix;
      inherit (lib) types;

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
        stdAddonNames
        ;

      tomlFormat = pkgs.formats.toml { };
      hostConfig = config;

      assistantModule =
        { name, config, ... }:
        let
          acfg = config;
        in
        {
          options = {
            enable = mkOption {
              type = types.bool;
              default = true;
              description = "Enable this Stage 2 Libri assistant.";
            };
            unitPrefix = mkOption {
              type = types.str;
              default = name;
              description = "Prefix for systemd units, runtime/state directories, and default system config directory.";
            };
            description = mkOption {
              type = types.str;
              default = "Libri core for ${name}";
              description = "Description for the core systemd unit.";
            };
            user = mkOption {
              type = types.str;
              default = name;
              description = "Unix account that runs the core daemon and its add-ons.";
            };
            group = mkOption {
              type = types.str;
              default = acfg.user;
              description = "Unix group for the core daemon and its add-ons.";
            };
            createUser = mkOption {
              type = types.bool;
              default = false;
              description = "Declare `users.users.<user>` and `users.groups.<group>` as a system account for this assistant.";
            };
            uid = mkOption {
              type = types.nullOr types.int;
              default = null;
              description = "Optional static numeric UID when `createUser` is enabled.";
            };
            gid = mkOption {
              type = types.nullOr types.int;
              default = null;
              description = "Optional static numeric GID when `createUser` is enabled.";
            };
            userHome = mkOption {
              type = types.str;
              default = acfg.home;
              description = "Home directory recorded in `/etc/passwd` when `createUser` is enabled.";
            };
            home = mkOption {
              type = types.str;
              default = acfg.dataDir;
              description = "Working directory for the core daemon.";
            };
            dataDir = mkOption {
              type = types.str;
              default = "/var/lib/${acfg.unitPrefix}-core";
              description = "State directory for `libri-core` (must live under `/var/lib/`).";
            };
            runtimeDir = mkOption {
              type = types.str;
              default = "/run/${acfg.unitPrefix}-core";
              description = "Runtime directory for `libri-core` sockets (must live under `/run/`).";
            };
            socketPath = mkOption {
              type = types.str;
              default = "${acfg.runtimeDir}/owner.sock";
              readOnly = true;
              description = "Owner Unix socket path for `libri-core`.";
            };
            clientSocketPath = mkOption {
              type = types.str;
              default = "${acfg.runtimeDir}/client.sock";
              readOnly = true;
              description = "Client Unix socket path for `libri-core`.";
            };
            clientsGroup = mkOption {
              type = types.str;
              default = "${acfg.unitPrefix}-clients";
              description = "Group granted access to `client.sock`.";
            };
            systemConfigDir = mkOption {
              type = types.str;
              default = "/etc/${acfg.unitPrefix}-core";
              description = "Deployment layer directory holding `libri.toml` (must live under `/etc/`).";
            };
            configDir = mkOption {
              type = types.nullOr types.str;
              default = null;
              description = "Optional person layer directory (`LIBRI_CONFIG_DIR`). When null, `libri-core` reads `$XDG_CONFIG_HOME/libri-core`.";
            };
            hippo2Unit = mkOption {
              type = types.nullOr types.str;
              default = null;
              description = "Optional hippo2 systemd unit verified by `${acfg.unitPrefix}-ready.service`.";
            };
            installUserCommands = mkOption {
              type = types.bool;
              default = true;
              description = "Install wrapped core and add-on CLI commands into `users.users.<user>.packages`.";
            };
            setSessionVariables = mkOption {
              type = types.bool;
              default = false;
              description = "Export `LIBRI_RUNTIME_DIR` and `LIBRI_DATA_DIR` in `environment.sessionVariables`.";
            };

            core = {
              locked = mkOption {
                type = types.bool;
                default = false;
                description = "Lock the deployment layer in `libri.toml` so the person layer cannot widen capabilities, override `mcp`/`clients`, or replace deployment skills.";
              };
              includeSeatMcp = mkOption {
                type = types.bool;
                default = false;
                description = "Include the seat's shared MCP servers (`browse`, `cloudflare`, `hob`, `money`, seat `hippo2`). Keep false for isolated assistants.";
              };
              path = mkOption {
                type = types.nullOr types.str;
                default = null;
                description = "Explicit `PATH` for the core service (controls which harness binaries are visible).";
              };
              harnesses = mkOption {
                type = types.attrsOf (
                  types.submodule {
                    options = {
                      child_mode = mkOption {
                        type = types.nullOr types.str;
                        default = null;
                        description = "Permission mode granted to cross-harness child sessions.";
                      };
                      tools = mkOption {
                        type = types.nullOr (types.listOf types.str);
                        default = null;
                        description = "Allow-list of built-in harness tools (e.g. `[\"AskUserQuestion\"]`); null leaves all built-in tools enabled.";
                      };
                      strict_mcp = mkOption {
                        type = types.nullOr types.bool;
                        default = null;
                        description = "Restrict harness to MCP servers declared by the core (`--strict-mcp-config`).";
                      };
                      acp = mkOption {
                        type = types.listOf types.str;
                        default = [ ];
                        description = "Command vector for an Agent Client Protocol harness.";
                      };
                    };
                  }
                );
                default = { };
                description = "Per-harness configuration written under `[harness.<name>]` in `libri.toml`.";
              };
              mcpServers = mkOption {
                type = types.attrsOf tomlFormat.type;
                default = { };
                description = "Additional MCP servers merged under `[mcp.<name>]` in `libri.toml`.";
              };
              extraEnv = mkOption {
                type = types.attrsOf types.str;
                default = { };
                description = "Extra environment variables set on the core systemd service.";
              };
              envCredentials = mkOption {
                type = types.attrsOf (
                  types.submodule {
                    options = {
                      credentialName = mkOption {
                        type = types.str;
                        description = "Name under `$CREDENTIALS_DIRECTORY` (systemd `LoadCredential`).";
                      };
                      path = mkOption {
                        type = types.str;
                        description = "Host secret file path passed to systemd `LoadCredential`.";
                      };
                    };
                  }
                );
                default = { };
                description = "Secrets loaded via systemd `LoadCredential` and exported as environment variables before exec'ing `libri-core`.";
              };
              authHeaderFiles = mkOption {
                type = types.attrsOf (
                  types.submodule {
                    options = {
                      credentialName = mkOption {
                        type = types.str;
                        description = "Name under `$CREDENTIALS_DIRECTORY` (systemd `LoadCredential`).";
                      };
                      path = mkOption {
                        type = types.str;
                        description = "Host secret file path passed to systemd `LoadCredential`.";
                      };
                      prefix = mkOption {
                        type = types.str;
                        default = "Bearer ";
                        description = "Prefix written before the trimmed secret value.";
                      };
                    };
                  }
                );
                default = { };
                description = "Secrets loaded via systemd `LoadCredential` and rendered as mode-0600 files under `runtimeDir` for `libri.toml` `{ file = ... }` headers.";
              };
              extraLoadCredentials = mkOption {
                type = types.listOf types.str;
                default = [ ];
                description = "Additional raw `LoadCredential` entries on the core service.";
              };
              supplementaryGroups = mkOption {
                type = types.listOf types.str;
                default = [ ];
                description = "Extra supplementary groups for the core service (besides `clientsGroup`).";
              };
              keepHoldersAcrossRestart = mkOption {
                type = types.bool;
                default = true;
                description = "Keep session holder processes alive across core daemon restarts (`KillMode=process`); set false for `KillMode=control-group`.";
              };
              extraServiceConfig = mkOption {
                type = types.attrsOf types.anything;
                default = { };
                description = "Additional systemd `serviceConfig` settings merged onto the core service.";
              };
            };

            bootstrap = {
              enable = mkOption {
                type = types.bool;
                default = false;
                description = "Run `<prefix>-bootstrap.service` to mint missing core credentials and ensure an open main session.";
              };
              hippo2TokenFile = mkOption {
                type = types.nullOr types.str;
                default = null;
                description = "Optional token file minted with `read` scope (`reach: all`) for this assistant's hippo2 instance.";
              };
              hippo2Owner = mkOption {
                type = types.nullOr types.str;
                default = null;
                description = "Ownership (`user:group`) applied to `hippo2TokenFile` when minted.";
              };
              mainSession = mkOption {
                type = types.nullOr (
                  types.submodule {
                    options = {
                      harness = mkOption {
                        type = types.str;
                        description = "Harness for the default `role=main` session.";
                      };
                      cwd = mkOption {
                        type = types.str;
                        description = "Working directory for the default `role=main` session.";
                      };
                      mode = mkOption {
                        type = types.str;
                        description = "Permission mode for the default `role=main` session.";
                      };
                    };
                  }
                );
                default = null;
                description = "When set, ensure an open `role=main` session exists during bootstrap.";
              };
            };

            gateway = {
              enable = mkOption {
                type = types.bool;
                default = false;
                description = "Run `libri-gateway` against this assistant's core.";
              };
              port = mkOption {
                type = types.port;
                default = 8953;
                description = "Loopback TCP port the gateway listens on for direct clients and health checks.";
              };
              listen = mkOption {
                type = types.str;
                default = "127.0.0.1:${toString acfg.gateway.port}";
                description = "Address the gateway binds for direct clients; the proxy uses its Unix socket.";
              };
              subdomain = mkOption {
                type = types.str;
                default = if acfg.unitPrefix == "libri" then "core" else acfg.unitPrefix;
                description = "Primary subdomain under `shipProxy.domain`.";
              };
              domain = mkOption {
                type = types.str;
                default = "${acfg.gateway.subdomain}.${hostConfig.shipProxy.domain}";
                description = "Public hostname of the gateway (used for `LIBRI_GATEWAY_URL`).";
              };
              aliases = mkOption {
                type = types.listOf types.str;
                default = [ ];
                description = "Further subdomains under `shipProxy.domain` that also serve this gateway.";
              };
              tailnetOwners = mkOption {
                type = types.listOf types.str;
                default = [ ];
                description = "Tailscale `login` or `login/device` entries admitted via `--tailnet-whois` (passed as repeated `--tailnet-owner`).";
              };
              tailnetOwnersEnvFile = mkOption {
                type = types.nullOr types.path;
                default = null;
                description = "Optional EnvironmentFile supplying LIBRI_GATEWAY_TAILNET_OWNER for `--tailnet-whois`.";
              };
              assistantName = mkOption {
                type = types.nullOr types.str;
                default = null;
                description = "Assistant name injected into served `index.html` via `<meta name=\"assistant\">` (`LIBRI_GATEWAY_ASSISTANT_NAME`).";
              };
              uiMode = mkOption {
                type = types.enum [
                  "full"
                  "simple"
                ];
                default = "full";
                description = "Web UI presentation mode (`LIBRI_GATEWAY_UI_MODE=simple` when `simple`; omitted for `full`).";
              };
              iroh = mkOption {
                type = types.bool;
                default = true;
                description = "Pass `--iroh` to `libri-gateway serve` for Iroh QUIC relay access beside the tailnet.";
              };
              user = mkOption {
                type = types.str;
                default = "${acfg.unitPrefix}-gateway";
                description = "System user running the gateway.";
              };
              group = mkOption {
                type = types.str;
                default = "${acfg.unitPrefix}-gateway";
                description = "System group running the gateway (nginx joins it to reach `proxy.sock`).";
              };
              uid = mkOption {
                type = types.nullOr types.int;
                default = null;
                description = "Static numeric UID for the gateway user (required when served add-ons enforce `--peer-uid`).";
              };
              gid = mkOption {
                type = types.nullOr types.int;
                default = null;
                description = "Optional static numeric GID for the gateway group.";
              };
              desktopVncSocket = mkOption {
                type = types.nullOr types.str;
                default = null;
                description = "Optional Unix socket path of the desktop VNC/RFB server (`LIBRI_GATEWAY_DESKTOP_VNC_SOCKET`).";
              };
            };

            a2a = {
              enable = mkOption {
                type = types.bool;
                default = false;
                description = "Run the inbound A2A HTTP receiver (`libri-a2a serve`) for this assistant.";
              };
              port = mkOption {
                type = types.nullOr types.port;
                default = null;
                description = "Loopback TCP port for the inbound A2A receiver.";
              };
              listen = mkOption {
                type = types.nullOr types.str;
                default = null;
                description = "Explicit loopback `host:port` override (defaults to `127.0.0.1:<port>`).";
              };
              peersFile = mkOption {
                type = types.str;
                default = "${acfg.dataDir}/a2a-peers.json";
                description = "JSON file mapping peer names to inbound tokens.";
              };
              tokenFile = mkOption {
                type = types.str;
                default = "${acfg.dataDir}/a2a.token";
                description = "File holding the non-approve core credential (`read,operate`, `reach: all`) for inbound A2A delivery.";
              };
              session = mkOption {
                type = types.nullOr types.str;
                default = null;
                description = "Optional target session id (`--session`); defaults to the active `role=main` session.";
              };
              name = mkOption {
                type = types.nullOr types.str;
                default = null;
                description = "Assistant name advertised in the inbound A2A Agent Card.";
              };
              person = mkOption {
                type = types.nullOr types.str;
                default = null;
                description = "Person name advertised in the inbound A2A Agent Card.";
              };
            };

            addons =
              genAttrs stdAddonNames (addonName: {
                enable = mkOption {
                  type = types.bool;
                  default = false;
                  description = "Give this assistant's sessions the `${addonName}` add-on.";
                };
                environment = mkOption {
                  type = types.attrsOf types.str;
                  default = { };
                  description = "Environment variables for `libri-${addonName}`.";
                };
              })
              |> recursiveUpdate {
                speech = {
                  provider = mkOption {
                    type = types.enum [
                      "local"
                      "openai"
                    ];
                    default = "local";
                    description = "Speech provider: `local` (host models, offline) or `openai` (OpenAI-compatible HTTPS endpoint).";
                  };
                  idleUnloadSecs = mkOption {
                    type = types.nullOr types.ints.unsigned;
                    default = null;
                    description = "Idle timeout in seconds before unloading local speech models (`0` keeps them loaded permanently).";
                  };
                  warmOnStart = mkOption {
                    type = types.bool;
                    default = false;
                    description = "Preload speech models when `libri-speech` starts.";
                  };
                  hexSocket = mkOption {
                    type = types.nullOr types.str;
                    default = null;
                    description = "Optional Unix socket path of `hex-speech-proxy` for STT delegation.";
                  };
                  hexSocketGroup = mkOption {
                    type = types.nullOr types.str;
                    default = null;
                    description = "Optional supplementary Unix group granted to the speech add-on daemon to reach `hexSocket`.";
                  };
                };
                wiki = {
                  enable = mkOption {
                    type = types.bool;
                    default = false;
                    description = "Give this assistant's sessions the `wiki` Obsidian vault MCP server.";
                  };
                  dir = mkOption {
                    type = types.nullOr types.str;
                    default = null;
                    description = "Obsidian vault directory served by `wiki serve DIR`.";
                  };
                  readOnly = mkOption {
                    type = types.bool;
                    default = false;
                    description = "Pass `--read-only` to `wiki serve`.";
                  };
                };
                yeomanImage = {
                  enable = mkOption {
                    type = types.bool;
                    default = false;
                    description = "Give this assistant's sessions the household `yeoman-image-mcp` server backed by `/run/yeoman-image.sock`.";
                  };
                  dir = mkOption {
                    type = types.nullOr types.str;
                    default = null;
                    description = "Directory where generated PNG images are saved.";
                  };
                };
                connect = {
                  enable = mkOption {
                    type = types.bool;
                    default = false;
                    description = "Enable `libri-connect` remote MCP relays, CLI wrapper, and OAuth renewal timer.";
                  };
                  dir = mkOption {
                    type = types.nullOr types.str;
                    default = null;
                    description = "Directory holding connections and OAuth sign-ins (`LIBRI_CONNECT_DIR`).";
                  };
                  environment = mkOption {
                    type = types.attrsOf types.str;
                    default = { };
                    description = "Additional environment variables for `libri-connect`.";
                  };
                  servers = mkOption {
                    type = types.listOf types.str;
                    default = [ ];
                    description = "Named remote connections exposed as `[mcp.<name>]` via `libri-connect serve <name>` with core approvals.";
                  };
                  renew = {
                    enable = mkOption {
                      type = types.bool;
                      default = true;
                      description = "Run a systemd timer calling `libri-connect renew` to keep OAuth refresh tokens fresh.";
                    };
                    interval = mkOption {
                      type = types.str;
                      default = "10min";
                      description = "Interval between renewal runs (`OnUnitActiveSec`).";
                    };
                  };
                };
              };
          };
        };

      pathInside = outer: inner: inner == outer || hasPrefix "${outer}/" inner;

      assistantAssertions =
        name: assistant:
        let
          info = assistantInfo assistant;
          restrictedHarness = any (h: h.strict_mcp == true || h.tools != null) (
            attrValues assistant.core.harnesses
          );
        in
        [
          {
            assertion = hasPrefix "/var/lib/" assistant.dataDir;
            message = "libri.assistants.${name}.dataDir must live under /var/lib/.";
          }
          {
            assertion = hasPrefix "/run/" assistant.runtimeDir;
            message = "libri.assistants.${name}.runtimeDir must live under /run/.";
          }
          {
            assertion = hasPrefix "/etc/" assistant.systemConfigDir;
            message = "libri.assistants.${name}.systemConfigDir must live under /etc/.";
          }
          {
            assertion =
              assistant.configDir == null
              || hasPrefix "/etc/" assistant.configDir
              || hasPrefix "/var/lib/" assistant.configDir;
            message = "libri.assistants.${name}.configDir must live under /etc/ or /var/lib/.";
          }
          {
            assertion =
              !restrictedHarness
              || (
                assistant.configDir != null
                && !(pathInside assistant.dataDir assistant.configDir)
                && !(pathInside assistant.home assistant.configDir)
                && !(pathInside assistant.userHome assistant.configDir)
              );
            message = "libri.assistants.${name}: restricted harnesses require a root-owned configDir outside dataDir and home so the assistant cannot write person-layer libri.toml.";
          }
          {
            assertion = !(info.gw.enable && info.servedAddons != [ ] && info.gw.uid == null);
            message = "libri.assistants.${name}.gateway.uid must be set when served add-ons enforce --peer-uid.";
          }
          {
            assertion = !(info.a2aServe && info.a2aCfg.port == null && info.a2aCfg.listen == null);
            message = "libri.assistants.${name}.a2a requires `port` or `listen` when enabled.";
          }
          {
            assertion = !(info.connectCfg.enable && info.connectDir == null);
            message = "libri.assistants.${name}.addons.connect requires `dir` or `environment.LIBRI_CONNECT_DIR` when enabled.";
          }
          {
            assertion = !(info.yeomanImageCfg.enable && info.yeomanImageCfg.dir == null);
            message = "libri.assistants.${name}.addons.yeomanImage requires `dir` when enabled.";
          }
          {
            assertion =
              !(
                assistant.bootstrap.enable
                && assistant.bootstrap.hippo2TokenFile != null
                && assistant.bootstrap.hippo2Owner == null
              );
            message = "libri.assistants.${name}.bootstrap.hippo2Owner must be set when hippo2TokenFile is set.";
          }
        ];

      # Cross-assistant isolation assertions: no two enabled assistants share a
      # unit prefix, runtime/state/config directory, gateway port, or A2A port.
      assistantNames = attrNames enabledAssistants;
      assistantPairs = concatMap (
        a: map (b: { inherit a b; }) (filter (b: a < b) assistantNames)
      ) assistantNames;
      pairAssertions = concatMap (
        { a, b }:
        let
          x = enabledAssistants.${a};
          y = enabledAssistants.${b};
        in
        [
          {
            assertion = x.unitPrefix != y.unitPrefix;
            message = "libri.assistants: ${a} and ${b} share unitPrefix ${x.unitPrefix}.";
          }
          {
            assertion = x.dataDir != y.dataDir;
            message = "libri.assistants: ${a} and ${b} share dataDir ${x.dataDir}.";
          }
          {
            assertion = x.runtimeDir != y.runtimeDir;
            message = "libri.assistants: ${a} and ${b} share runtimeDir ${x.runtimeDir}.";
          }
          {
            assertion = x.systemConfigDir != y.systemConfigDir;
            message = "libri.assistants: ${a} and ${b} share systemConfigDir ${x.systemConfigDir}.";
          }
          {
            assertion = !(x.gateway.enable && y.gateway.enable && x.gateway.port == y.gateway.port);
            message = "libri.assistants: ${a} and ${b} share gateway port ${toString x.gateway.port}.";
          }
          {
            assertion = !(x.a2a.enable && y.a2a.enable && x.a2a.port != null && x.a2a.port == y.a2a.port);
            message = "libri.assistants: ${a} and ${b} share a2a port ${toString x.a2a.port}.";
          }
        ]
      ) assistantPairs;
    in
    {
      options.libri = {
        assistants = mkOption {
          type = types.attrsOf (types.submodule assistantModule);
          default = { };
          description = "Independent Stage 2 Libri assistants running on this host.";
        };

        deploy.extraAddons = mkOption {
          type = types.listOf types.str;
          default = [ ];
          description = "Additional flake add-on names built and linked by `deploy_libri.sh` even when no assistant currently enables them.";
        };
      };

      config.assertions =
        pairAssertions ++ concatMap (x: x) (mapAttrsToList assistantAssertions enabledAssistants);
    };
}
