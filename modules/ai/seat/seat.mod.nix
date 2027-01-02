# The AI seat: one fenced, unprivileged account where Claude Code, Codex and
# OpenCode share the project state and hippo. Its home is composed here; the primary user's agent CLIs come from `dev` instead.
{
  inputs,
  lib,
  self,
  ...
}:
let
  sharedServers = {
    cloudflare = {
      command = "/run/current-system/sw/bin/kestrel-cloudflare-mcp";
      args = [ ];
    };
    acta = {
      command = "/run/current-system/sw/bin/acta";
      args = lib.lists.singleton "mcp";
    };
    dux = {
      command = "/home/bridge/.local/state/tern/remote-bin/dux";
      args = lib.lists.singleton "mcp";
    };
  };

  # The shared servers, and those other modules add (`seat.extraMcpServers`)
  # for the harness surfaces each names: `libri` (every turn of the seat's
  # Libri, in any harness), `codex` and `opencode` (each at a terminal).
  surfaces = [
    "libri"
    "codex"
    "opencode"
  ];
  serversFor =
    surface: seat:
    sharedServers
    // lib.attrsets.mapAttrs (_: added: added.server) (
      lib.attrsets.filterAttrs (_: added: lib.lists.elem surface added.agents) seat.extraMcpServers
    );
in
{
  flake.homeModules.cockpit =
    {
      lib,
      osConfig,
      pkgs,
      ...
    }:
    let
      inherit (lib.ship) opencode topology;
      inherit (lib.attrsets) mapAttrs;
      inherit (lib.lists) singleton;
      inherit (lib.strings) toJSON;

      # Run cargo builds in a disposable user-level build.slice scope so a
      # runaway rustc OOM kills only the build instead of freezing/killing
      # tern daemon, omp, or the desktop. No CPUQuota: full 48 threads when idle.
      scopedCargo = lib.hiPrio (
        pkgs.writeShellScriptBin "cargo" ''
          real="${pkgs.cargo}/bin/cargo"
          if [ "''${CARGO_UNSCOPED:-}" = "1" ] || grep -q 'build\.slice' /proc/self/cgroup 2>/dev/null; then
            exec "$real" "$@"
          fi
          uid="$(id -u)"
          export XDG_RUNTIME_DIR="''${XDG_RUNTIME_DIR:-/run/user/$uid}"
          export DBUS_SESSION_BUS_ADDRESS="''${DBUS_SESSION_BUS_ADDRESS:-unix:path=$XDG_RUNTIME_DIR/bus}"
          if [ -S "$XDG_RUNTIME_DIR/bus" ] && command -v systemd-run >/dev/null 2>&1; then
            echo 900 > /proc/self/oom_score_adj 2>/dev/null || true
            exec systemd-run --user --quiet --scope --slice=build.slice \
              -p CollectMode=inactive-or-failed \
              -p CPUWeight=10 \
              -p IOWeight=10 \
              -p MemorySwapMax=4G \
              -p ManagedOOMMemoryPressure=kill \
              -p ManagedOOMSwap=kill \
              -p OOMPolicy=kill \
              -- "$real" "$@"
          fi
          exec "$real" "$@"
        ''
      );
    in
    {
      home.packages = singleton scopedCargo;
      home.sessionVariables = opencode.environment;

      # Libri's omp turns read the same file; omp takes providers only from
      # its home. Forced, so a stray file there never fails activation.
      home.file.".omp/agent/models.yml".force = true;
      home.file.".omp/agent/models.yml".text = opencode.ompModels {
        local = {
          baseURL = "http://${topology.seatInferenceAddr}:${toString osConfig.inference.port}/v1";
          models = osConfig.inference.ompModels;
        };
        providerIcons.agy = "provider:google-antigravity";
      };

      # The baseURL uses the seat-plane address because the slice fence
      # admits that /32, not 127.0.0.1.
      home.file.".config/opencode/opencode.jsonc" = {
        force = true;
        text = toJSON (
          opencode.config {
            name = "water local inference";
            baseURL = "http://${topology.seatInferenceAddr}:${toString osConfig.inference.port}/v1";
            models = osConfig.inference.openCodeModels;
            extraMcp =
              serversFor "opencode" osConfig.seat
              |> mapAttrs (
                _: server:
                if server ? url then
                  {
                    type = "remote";
                    inherit (server) url;
                    enabled = true;
                  }
                else
                  {
                    type = "local";
                    command = singleton server.command ++ server.args;
                    enabled = true;
                  }
              );
          }
        );
      };
    };

  flake.nixosModules.lab = self.nixosModules.seat;
  flake.nixosModules.seat =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) mapAttrs;
      inherit (lib.lists) singleton;
      inherit (lib.ship) fences topology;
      inherit (topology) seat;

      json = pkgs.formats.json { };
      toml = pkgs.formats.toml { };
      cfg = config.seat;
    in
    {
      # Host-wide settings of the seat's agent CLIs, which several modules
      # contribute to.
      options.seat = {
        claudeSettings = lib.options.mkOption {
          inherit (json) type;
          default = { };
          description = "Claude Code managed settings, for every launcher.";
        };
        mcpServers = lib.options.mkOption {
          inherit (json) type;
          readOnly = true;
          description = "The MCP servers of the seat's Libri turns, in Claude Code's shape.";
        };
        extraMcpServers = lib.options.mkOption {
          default = { };
          description = "MCP servers other modules add beside the shared ones, each to the harness surfaces it names.";
          type = lib.types.attrsOf (
            lib.types.submodule {
              options = {
                server = lib.options.mkOption {
                  inherit (json) type;
                  description = "The server: `command` and `args`, or `url`.";
                };
                agents = lib.options.mkOption {
                  type = lib.types.listOf (lib.types.enum surfaces);
                  default = surfaces;
                  description = "The harness surfaces that get the server: `libri`, `codex`, `opencode`; every one by default.";
                };
              };
            }
          );
        };
        codexConfig = lib.options.mkOption {
          inherit (toml) type;
          default = { };
          description = "Codex's system config layer.";
        };
      };

      config = {
        # No wheel, no Nix trust, and no host/service secrets; its sole
        # provider key is part of the model boundary. A Tailscale SSH session
        # would run under tailscaled's cgroup and bypass the slice fence below.
        users.users.${seat.user} = {
          isNormalUser = true;
          inherit (seat) uid home;
          group = seat.user;
          description = "AI seat";
          # Group-enterable so the primary user can reach the seat's files.
          homeMode = "750";
          openssh.authorizedKeys.keys = lib.ship.keys.admin;
          # journal reads; models grants writes to the model directory.
          extraGroups = [
            "systemd-journal"
            "models"
            "mistral-auth"
          ];
        };
        users.groups.${seat.user}.gid = seat.uid;

        users.users.${config.primaryUser}.extraGroups = singleton seat.user;

        home-manager.users.${seat.user} = {
          imports = [
            self.homeModules.default
            self.homeModules.dev
            self.homeModules.cockpit
          ];
          home.username = seat.user;
          home.homeDirectory = seat.home;
          home.stateVersion = config.system.stateVersion;
        };

        # git refuses another user's repo without this, and honours it only
        # from a global config file, never via -c or the environment.
        home-manager.users.${config.primaryUser}.programs.git.settings.safe.directory =
          "${seat.home}/ark/monix";

        # Address filter on every process this user runs, both directions and
        # all interfaces, including the tailnet, which Tailscale ACLs cannot
        # restrict per-user. Filtering is port-blind, so admitting 127.0.0.1
        # would expose every loopback service; llama-swap gets a dedicated
        # loopback address instead.
        systemd.slices."user-${toString seat.uid}".sliceConfig = {
          IPAddressAllow = [
            "127.0.0.53/32"
            "${topology.seatInferenceAddr}/32"
          ];
          IPAddressDeny = fences.internetOnlyDeny ++ [
            "127.0.0.0/8"
            "::1/128"
          ];
        };

        # One-way admin access: primaryUser (katara) can run commands or signal
        # processes as the AI seat (bridge) without a password, while bridge
        # stays completely walled off from primaryUser and root.
        security.sudo.extraRules = singleton {
          users = singleton config.primaryUser;
          runAs = seat.user;
          commands = singleton {
            command = "ALL";
            options = singleton "NOPASSWD";
          };
        };

        # Must exist before the first session keys its project state to it;
        # symmetric default ACLs on ark/ and hold/ let primaryUser and bridge
        # both read/write/exec files there seamlessly without ownership fights.
        systemd.tmpfiles.rules = [
          "d ${seat.home}/cockpit 0750 ${seat.user} ${seat.user} -"
          "a+ ${seat.home}/ark - - - - d:u:${config.primaryUser}:rwX,d:u:${seat.user}:rwX,u:${config.primaryUser}:rwX,u:${seat.user}:rwX"
          "a+ ${seat.home}/hold - - - - d:u:${config.primaryUser}:rwX,d:u:${seat.user}:rwX,u:${config.primaryUser}:rwX,u:${seat.user}:rwX"
        ];

        programs.tmux.enable = true;
        programs.tmux.historyLimit = 50000;
        # terminal-features asserts OSC 52 support even when TERM's terminfo
        # does not advertise Ms.
        programs.tmux.extraConfig = ''
          set -g set-clipboard on
          set -as terminal-features ',*:clipboard'
        '';

        environment.systemPackages = [
          inputs.agenix.packages.${pkgs.stdenv.hostPlatform.system}.default
          pkgs.python3
          pkgs.jq
        ];

        # Authentication, project trust and session state remain per-user;
        # the host's policy is an immutable layer under every launcher.
        environment.etc."codex/config.toml".source =
          toml.generate "codex-system-config.toml" cfg.codexConfig;
        environment.etc."claude-code/managed-settings.json".source =
          json.generate "claude-managed-settings.json" cfg.claudeSettings;

        seat.codexConfig.mcp_servers =
          serversFor "codex" cfg
          |> mapAttrs (
            _: server:
            server
            // {
              default_tools_approval_mode = "writes";
              startup_timeout_sec = 20;
              tool_timeout_sec = 120;
            }
          );
        # Plain commits: Claude Code otherwise adds Co-Authored-By, PR text
        # and session links. Codex adds none unless codex_git_commit is on.
        seat.claudeSettings.attribution = false;
        # The engineer deploys routine changes; the auto-mode classifier would
        # otherwise refuse. Fenced deploys stay the captain's: `--approve`
        # asks for a wheel password.
        seat.claudeSettings.permissions.allow = singleton "Bash(switcharoo)";
        seat.mcpServers =
          serversFor "libri" cfg
          |> mapAttrs (_: server: server // { type = if server ? url then "http" else "stdio"; });
      };
    };
}
