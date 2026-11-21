# Libri on Water (Libri's nix/module.nix): one assistant per person, each in
# the endless web chat of its own Libri, with its own memory. `libri` is the
# seat itself behind that chat, Bridge for Dylan on the seat's logins, tools
# and hippo. `suki` is Gab's: Libri as anyone installs it, sandboxed under her
# own user, its hippo its own child, with a computer for code
# (assistant-computer.mod.nix). Both assistants and the seat's core daemon
# run the build at seat.libriBuild, which deploy_libri.sh moves and restarts
# them on, so a Libri change needs no switch here.
#
# Libri keeps every word of its prompts itself: each instance's rules,
# opening with who it is, in AGENTS.md and the host's facts in HOST.md, in
# its state, edited in Settings. This module installs and configures it, and
# writes none.
#
# All of Libri's settings sit in its config file: an unknown key stops the
# build from starting. Each offers the harnesses on its own PATH; Suki's
# holds only Claude Code.
#
# Model calls reach only what the instance's MCP file names. Suki has pictures
# (assistant-image.py), drawn by the image service, the only assistant-side
# holder of a Codex login, and Home Assistant's own MCP server. Fastmail is a
# sign-in in Libri's Settings > Connections, as on the seat.
#
# The two assistants reach each other over A2A as peers, paired in Libri's
# Settings > Hosts > Peers with a credential of their own (Libri's peers.rs),
# which each keeps in its state. A message lands in the other's chat as a
# note. Memories stay apart: nothing else passes between them.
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
      inherit (lib.attrsets) optionalAttrs recursiveUpdate;
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe getExe';
      inherit (lib.modules) mkForce;
      inherit (lib.strings) readFile concatStringsSep;
      inherit (lib.ship) fences computers topology;

      seat = topology.seat;
      core = "${seat.libriBuild}/bin/libri-core";
      coreSocket = "/run/libri-core/owner.sock";
      seatPath = concatStringsSep ":" [
        "/etc/profiles/per-user/${seat.user}/bin"
        "/run/wrappers/bin"
        "/run/current-system/sw/bin"
      ];
      # The assistants' sites: a directory each, read by nginx as its group.
      pages = "/var/lib/yeoman-pages";
      host = sub: "https://${sub}.${config.shipProxy.domain}";

      ports = {
        libri = 8951;
        suki = 8952;
      };
      # What both configs say alike.
      shared = {
        harness = {
          default = "claude";
          model = "opus";
        };
        tools.usage = "/run/usage.sock";
        # What the System tile and the `system` tool watch on Water: the
        # units the house leans on, and the disks that fill.
        system = {
          services = [
            "frigate"
            "hob"
            "immich-server"
            "nix-daemon"
            "libri"
            "hippo2"
          ];
          mounts = [
            "/"
            "/nix"
            "/srv/storage"
          ];
        };
      };
      site = unit: subdomain: login: {
        # Each person's instance is its own host on its own port, reachable
        # at Water's tailnet address for the app served at app.libri.is, as
        # Paseo's daemon is (0.0.0.0:6768): the firewall trusts only
        # tailscale0, so the LAN and the bridges still cannot reach it.
        # Chromium calls it from the https copy (after its local-network
        # prompt), Safari from the http one.
        listen = "0.0.0.0:${toString ports.${unit}}";
        url = host subdomain;
        pages = "${pages}/${unit}";
        # Page links open in the Library of the app at app.libri.is, on
        # whichever host the reader has open.
        pages_url = "https://app.libri.is";
        # The tailnet is the sign-in: tailscaled names each caller, only this
        # person's login gets in, signed in with no pairing; loopback (the
        # machine itself) stays in.
        tailnet = login;
        origins = "https://app.libri.is,http://app.libri.is";
      };

      image = pkgs.writers.writePython3Bin "yeoman-image-mcp" {
        libraries = singleton pkgs.python3Packages.mcp;
        flakeIgnore = singleton "E501";
      } (readFile ./assistant-image.py);

      # One connection, one picture: the description on stdin, the PNG out.
      # Codex keeps each thread's pictures under its thread id.
      draw = pkgs.writeShellApplication {
        name = "yeoman-image";
        runtimeInputs = [
          pkgs.codex
          pkgs.jq
          pkgs.coreutils
        ];
        text = ''
          description=$(head -c 4000)
          model=gpt-6-luna
          cd "$(mktemp -d)"
          out=$(timeout 300 codex exec --skip-git-repo-check --ephemeral \
            --ignore-user-config --ignore-rules -s read-only \
            -m "$model" -c model_reasoning_effort=low --json \
            "Make exactly one picture with your image tool from the description below, then answer only: done.

          $description" < /dev/null)
          # One journal line per picture, where `usage` counts the
          # household's share of the subscription.
          jq -rR --arg m "$model" 'fromjson? | select(.type == "turn.completed") | .usage
            | "yeoman-image: tokens model=\($m) input=\(.input_tokens - .cached_input_tokens) cache_read=\(.cached_input_tokens) cache_write=0 output=\(.output_tokens)"' <<< "$out" >&2
          id=$(jq -rR 'fromjson? | select(.type == "thread.started") | .thread_id' <<< "$out" | head -1)
          [ -n "$id" ] || exit 1
          dir="$CODEX_HOME/generated_images/$id"
          trap 'rm -rf "$dir"' EXIT
          for f in "$dir"/*.png; do
            cat "$f"
            exit 0
          done
          exit 1
        '';
      };

      # What Libri adds to its own tools on the seat's turns. Not web:
      # Libri's own web_search and web_fetch reach Parallel for every
      # harness, with its retries. Not hippo2: Libri hands every turn its
      # memory itself (memory.command), naming the memory a turn is in.
      seatMcp = (pkgs.formats.json { }).generate "seat-libri-mcp.json" {
        mcpServers =
          removeAttrs config.seat.mcpServers [
            "web"
            "hippo2"
          ]
          # The house (hob.mod.nix): its cameras, weather, air and calendar,
          # and the cards Libri draws for them.
          // optionalAttrs (config.services ? hob && config.services.hob.enable) {
            hob = {
              type = "http";
              url = "http://127.0.0.1:${toString config.services.hob.port}/mcp";
            };
          }
          // moneyMcp;
      };
      # The household's money (money.mod.nix): its reads and the page's four
      # changes, for both assistants.
      moneyMcp = optionalAttrs (config.systemd.services ? money) {
        money = {
          type = "http";
          url = "http://127.0.0.1:${toString config.money.mcpPort}/mcp";
        };
      };
      # OpenCode and omp on the host's provider keys, as the seat has them:
      # each harness reads the keys from its own config, so Libri holds none.
      keys = {
        keyFile = config.secrets.opencode-key.path;
        deepseekKeyFile = config.secrets.deepseek-key.path;
        abliterationKeyFile = config.secrets.abliteration-key.path;
      };
      openCodeConfig = pkgs.writeText "libri-opencode.json" (
        lib.strings.toJSON {
          "$schema" = "https://opencode.ai/config.json";
          provider = lib.ship.opencode.providers keys;
        }
      );
      suki = "/var/lib/suki";
      sukiDesk = "${computers.desks}/suki";
      # The servers Gab added beside Libri's own, which the daemon hands
      # every turn itself.
      sukiMcp = (pkgs.formats.json { }).generate "suki-mcp.json" {
        mcpServers = {
          image = {
            type = "stdio";
            command = getExe image;
            args = singleton "${suki}/outbox";
          };
          home = {
            type = "http";
            url = "http://127.0.0.1:${toString config.shipProxy.routes.ha.port}/api/mcp";
            headers.Authorization = "Bearer @HOME_TOKEN@";
          };
        }
        // moneyMcp;
      };
      # Claude Code bills to the key in its environment. systemd reads the
      # unit's EnvironmentFile between ExecStartPre and ExecStart, so the key
      # rides a credential and never sits in a file past the unit's life.
      claudeKey = pkgs.writeShellScript "claude-key" ''
        umask 077
        printf 'ANTHROPIC_API_KEY=%s\n' "$(< "$CREDENTIALS_DIRECTORY/claude-key")" > "$RUNTIME_DIRECTORY/claude.env"
      '';
      # The seat's claude on the setup token, the same way, not the browser
      # login in ~/.claude: that one rotates, and a refused renewal blanked it
      # on 10-30. The unit's other harnesses inherit it, but they run as the
      # seat, which could read that login anyway.
      claudeToken = pkgs.writeShellScript "claude-token" ''
        umask 077
        printf 'CLAUDE_CODE_OAUTH_TOKEN=%s\n' "$(< "$CREDENTIALS_DIRECTORY/claude-token")" > "$RUNTIME_DIRECTORY/claude.env"
      '';
      startCore = pkgs.writeShellScript "start-libri-core" ''
        CLAUDE_CODE_OAUTH_TOKEN=$(< "$CREDENTIALS_DIRECTORY/claude-token") || exit 1
        export CLAUDE_CODE_OAUTH_TOKEN
        exec ${core} --runtime-dir "$RUNTIME_DIRECTORY" --data-dir "$STATE_DIRECTORY" daemon --no-holder-scope
      '';
      # The tokens rise from their credentials into a private copy of the file.
      sukiMcpTokens = pkgs.writeShellScript "suki-mcp-tokens" ''
        umask 077
        ${getExe pkgs.gnused} \
          -e "s|@HOME_TOKEN@|$(${getExe' pkgs.coreutils "tr"} -d '\r\n' < "$CREDENTIALS_DIRECTORY/home")|" \
          ${sukiMcp} > "$RUNTIME_DIRECTORY/mcp.json"
      '';

      # The resolver on loopback and the internet for the model; not the
      # tailnet, the LAN or the seat's loopback address.
      fence = {
        IPAddressAllow = fences.loopback;
        IPAddressDeny = fences.internetOnlyDeny ++ singleton "127.0.0.0/8";
      };
      sukiSandbox = lib.ship.hardened.tenant // {
        User = "suki";
        Group = "suki";
        SupplementaryGroups = [
          "yeoman-image"
          "usage"
          computers.deskGroup
        ];
        RestrictAddressFamilies = [
          "AF_UNIX"
          "AF_INET"
          "AF_INET6"
        ];
        EnvironmentFile = "-%t/%N/claude.env";
      };
      inherit (lib.options) mkOption;
      inherit (lib) types;
      limits = config.libri.limits;
    in
    {
      imports = singleton inputs.libri.nixosModules.default;

      # The cgroup limits Libri sets below itself (Libri's cgroup.rs), as
      # `file=value` pairs, on a host that delegates the unit its cgroup.
      # Null leaves Libri's own: no move for server and harness, and the
      # browser's built-in cap.
      options.libri.limits = {
        server = mkOption {
          type = types.nullOr types.str;
          default = null;
          description = "Limits for the daemon's own `server` leaf (LIBRI_SERVER_CGROUP).";
        };
        harness = mkOption {
          type = types.nullOr types.str;
          default = null;
          description = "Limits for the `harness` cgroup every harness and what it runs share (LIBRI_HARNESS_CGROUP).";
        };
        browser = mkOption {
          type = types.nullOr types.str;
          default = null;
          description = "Limits for the agents' `browser` cgroup (LIBRI_BROWSER_CGROUP).";
        };
      };

      config = {

        services.libri.instances.libri = {
          package = seat.libriBuild;
          inherit (seat) user;
          # One browser for agents: logged out until Dylan allows a site's logins.
          agentBrowser.enable = true;
          settings = recursiveUpdate shared {
            name = "Bridge";
            person = "Dylan";
            # One address for the household: Dylan's Libri answers on the
            # tailnet port and passes Gab's devices on to hers, by tailscaled's
            # word on who is calling.
            daemon = site "libri" "si" "owner@tailnet.example" // {
              forward = "gabcaminiti10@gmail.com=http://127.0.0.1:${toString ports.suki}";
            };
            hippo = {
              dir = seat.hippo;
              # The seat's hippo (seat/hippo.mod.nix serves it); the title its
              # history already goes under.
              shared = "Bridge";
            };
            # The memory every turn recalls from: the seat's hippo2
            # (seat/hippo2.mod.nix), the program that finds its memories.
            memory.command = "${lib.meta.getExe config.services.hippo2.finalPackage} mcp";
            harness = {
              mcp = toString seatMcp;
              efforts = "low,medium,high,xhigh,max";
              # llm-agents installs OpenCode 2 under this name (agent-clis.mod.nix).
              opencode.command = "opencode2";
            };
          };
        };

        services.libri.instances.suki = {
          package = seat.libriBuild;
          harnesses = singleton pkgs.claude-code;
          settings = recursiveUpdate shared {
            name = "Suki";
            person = "Gab";
            style = "Gab likes a slightly warmer tone.";
            # Gab's devices reach Suki through Dylan's Libri; the shared Mac,
            # on the tailnet as Dylan's device metal, reaches it on its own
            # port, where only Gab and that one device get in.
            daemon = site "suki" "suki" "gabcaminiti10@gmail.com,owner@tailnet.example/metal";
            # Gab's assistant reaches no memory of Dylan's: hippo2 on the
            # seat holds Dylan's.
            memory.command = "";
            harness = {
              mcp = "/run/suki/mcp.json";
              # An assistant: Libri's tools only, no shell or files.
              coding = "0";
            };
            computer = {
              run = "http://${computers.addr computers.indexes.suki}:${toString computers.runPort}";
              runs = sukiDesk;
            };
          };
        };

        # yeoman-image holds the household's one Codex login, on the ChatGPT
        # subscription; the assistants reach only its socket. Log in once,
        # with the codex from the unit's script (not on PATH), after
        # `sudo install -d -o yeoman-image -g yeoman-image -m 700 /var/lib/yeoman-image`:
        # sudo -u yeoman-image env HOME=/var/lib/yeoman-image CODEX_HOME=/var/lib/yeoman-image <codex> login --device-auth
        users.users.yeoman-image = {
          isSystemUser = true;
          group = "yeoman-image";
          home = "/var/lib/yeoman-image";
        };
        users.groups.yeoman-image = { };

        # Each serves its host itself: the chat at the root, the pages beside
        # it. Server-sent events stream as they come; uploads may be as big as
        # the chat takes (UPLOAD_MAX in site.rs).
        shipProxy.routes =
          {
            libri = "si";
            suki = "suki";
          }
          |> lib.attrsets.mapAttrs (
            n: subdomain: {
              inherit subdomain;
              port = ports.${n};
              proxyExtra = "proxy_buffering off; client_max_body_size 100m;";
            }
          );

        systemd.tmpfiles.settings.yeoman-pages = {
          ${pages}.d = {
            user = "root";
            group = "root";
            mode = "0751";
          };
          "${pages}/libri".d = {
            user = seat.user;
            group = "nginx";
            mode = "2750";
          };
          "${pages}/suki".d = {
            user = "suki";
            group = "nginx";
            mode = "2750";
          };
        };

        # An instance's Libri build link lives in a directory the seat owns,
        # and the seat restarts its units after rebuilding the link.
        systemd.tmpfiles.settings.yeoman-builds."/var/lib/libri-build".d = {
          user = seat.user;
          group = seat.user;
          mode = "0755";
        };
        security.polkit.extraConfig = ''
          polkit.addRule(function (action, subject) {
            if (action.id == "org.freedesktop.systemd1.manage-units" &&
                ["hippo.service", "libri.service", "libri-core.service", "suki.service"].indexOf(action.lookup("unit")) >= 0 &&
                ["start", "stop", "restart"].indexOf(action.lookup("verb")) >= 0 &&
                subject.user == "${seat.user}") {
              return polkit.Result.YES;
            }
          });
        '';

        systemd.sockets.yeoman-image = {
          description = "Pictures for the household assistants";
          wantedBy = singleton "sockets.target";
          socketConfig = {
            ListenStream = "/run/yeoman-image.sock";
            Accept = true;
            MaxConnections = 2;
            SocketMode = "0660";
            SocketGroup = "yeoman-image";
          };
        };

        systemd.services = {
          # The seat itself behind Libri's site: Bridge, on the seat's logins
          # and privileges, so none of the service's defaults apply.
          libri = {
            description = "Bridge in Dylan's web chat";
            # A restart ends every turn and worker under way, so a switch
            # leaves Libri running: libri-release restarts it once it is quiet
            # (seat/libri-deploy.mod.nix), and that restart reads what the
            # switch changed. Its settings name store paths such as Chromium's,
            # so without this every nixpkgs update restarted it mid-work.
            restartIfChanged = false;
            after = [
              "hippo.service"
              "libri-core.service"
            ];
            wants = [
              "hippo.service"
              "libri-core.service"
            ];
            environment =
              optionalAttrs (limits.server != null) { LIBRI_SERVER_CGROUP = limits.server; }
              // optionalAttrs (limits.harness != null) { LIBRI_HARNESS_CGROUP = limits.harness; }
              // optionalAttrs (limits.browser != null) { LIBRI_BROWSER_CGROUP = limits.browser; }
              // {
                # The seat's home-manager packages, its claude among them.
                PATH = mkForce seatPath;
                LIBRI_CORE_SOCKET = coreSocket;
                OPENCODE_CONFIG = toString openCodeConfig;
              };
            serviceConfig = {
              # No core dumps from what the workers run: a test browser that
              # crash-loops at start (13 Chromium dumps in six minutes, Nov 13)
              # sends each through systemd-coredump, whose slice peaked at 37 GB
              # beside the builds. Children inherit the limit.
              LimitCORE = 0;
              SupplementaryGroups = [
                "usage"
                "opencode-auth"
              ];
              LoadCredential = "claude-token:${config.secrets.agent-claude-token.path}";
              RuntimeDirectory = "libri";
              RuntimeDirectoryMode = "0700";
              ExecStartPre = claudeToken;
              EnvironmentFile = "-%t/%N/claude.env";
              WorkingDirectory = seat.home;
              NoNewPrivileges = false;
              ProtectSystem = false;
              PrivateTmp = false;
              # A restart ends the turn under way; the next message starts
              # afresh from the memory.
              Restart = "always";
              RestartSec = 10;
              # Each turn's claude and what it runs.
              MemoryHigh = "12G";
            };
          };

          libri-core = {
            description = "Libri core for the seat";
            wantedBy = singleton "multi-user.target";
            restartIfChanged = false;
            unitConfig.ConditionFileIsExecutable = core;
            environment.PATH = mkForce seatPath;
            serviceConfig = {
              User = seat.user;
              Group = seat.user;
              WorkingDirectory = seat.home;
              SupplementaryGroups = singleton "usage";
              LoadCredential = "claude-token:${config.secrets.agent-claude-token.path}";
              StateDirectory = "libri-core";
              StateDirectoryMode = "0700";
              RuntimeDirectory = "libri-core";
              RuntimeDirectoryMode = "0700";
              # Detached holders keep their sockets across a daemon stop and start.
              RuntimeDirectoryPreserve = true;
              # The seat's user scopes deny loopback MCP and sit outside work.slice.
              # Keep the holders in this cgroup and stop only the daemon.
              KillMode = "process";
              ExecStart = startCore;
              ExecStartPost = "${getExe pkgs.curl} --fail --silent --output /dev/null --retry 12 --retry-all-errors --retry-delay 1 --max-time 1 --unix-socket ${coreSocket} http://localhost/v1/host";
              Type = "exec";
              TimeoutStartSec = 20;
              Restart = "always";
              RestartSec = 10;
              LimitCORE = 0;
            };
          };

          # An up unit isn't a working Libri. This proves its site, its tool
          # server and its hippo; a failure here makes switcharoo roll the
          # deploy back.
          libri-ready = {
            description = "Proves Bridge's Libri answers";
            wantedBy = singleton "multi-user.target";
            after = [
              "libri.service"
              "hippo.service"
            ];
            restartTriggers = [
              config.systemd.units."libri.service".unit
              config.systemd.units."hippo.service".unit
            ];
            unitConfig.RequiresMountsFor = seat.hippo;
            environment.HIPPO_DIR = seat.hippo;
            path = [
              pkgs.coreutils
              pkgs.curl
              pkgs.jq
            ];
            serviceConfig = {
              Type = "oneshot";
              RemainAfterExit = true;
              User = seat.user;
              TimeoutStartSec = 180;
            };
            script = ''
              site=http://127.0.0.1:${toString ports.libri}/api/host
              # Wait until Libri answers and its tool server is up. The tool
              # server: the daemon checks it itself, as its credentials are in
              # its own unit; tools is null while that runs, and a build older
              # than the check has no such field and passes. A refused
              # connection counts as not yet: a switch can restart Libri after
              # the first answer, and a probe that stopped there rolled back
              # healthy deploys.
              for _ in $(seq 85); do
                curl -fsS -m3 "$site" | jq -e '(has("tools") | not) or .tools == true' >/dev/null && break
                sleep 1
              done
              curl -fsS -m3 "$site" | jq -e '(has("tools") | not) or .tools == true' >/dev/null
              # hippo is Type=simple: "started" comes seconds before its socket.
              for _ in $(seq 40); do
                timeout 5 ${seat.libriBuild}/bin/hippo status >/dev/null && break
                sleep 1
              done
              timeout 30 ${seat.libriBuild}/bin/hippo status >/dev/null
            '';
          };

          suki = {
            description = "Suki, Gab's household assistant";
            # As Libri's above: libri-release restarts both when quiet.
            restartIfChanged = false;
            serviceConfig = sukiSandbox // {
              SupplementaryGroups = sukiSandbox.SupplementaryGroups ++ singleton computers.deskGroup;
              LoadCredential = [
                "claude-key:${config.secrets.suki-claude-key.path}"
                "home:${config.secrets.yeoman-home-token.path}"
              ];
              RuntimeDirectory = "suki";
              RuntimeDirectoryMode = "0700";
              ExecStartPre = [
                claudeKey
                sukiMcpTokens
              ];
              Restart = "always";
              RestartSec = 10;
              ReadWritePaths = [
                "${pages}/suki"
                sukiDesk
              ];
              SocketBindAllow = "tcp:${toString ports.suki}";
            };
          };

          "yeoman-image@" = {
            description = "One picture for a household assistant";
            environment = {
              HOME = "/var/lib/yeoman-image";
              CODEX_HOME = "/var/lib/yeoman-image";
            };
            serviceConfig =
              lib.ship.hardened.tenant
              // fence
              // {
                User = "yeoman-image";
                Group = "yeoman-image";
                StateDirectory = "yeoman-image";
                StateDirectoryMode = "0700";
                ExecStart = getExe draw;
                StandardInput = "socket";
                StandardOutput = "socket";
                StandardError = "journal";
                # Hides the seat's Codex config and its MCP servers.
                BindReadOnlyPaths = singleton "${pkgs.emptyDirectory}:/etc/codex";
              };
          };
        };
      };
    };
}
