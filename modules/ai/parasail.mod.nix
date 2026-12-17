# Parasail real-time desktop guide, driver, and headless Bridge MCP.
{ self, inputs, ... }:
{
  flake.nixosModules.lab = self.nixosModules.parasail;
  flake.nixosModules.parasail =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.lists) optionals singleton;
      inherit (lib.meta) getExe getExe';
      inherit (lib.modules) mkIf;
      inherit (lib.options) mkEnableOption mkOption;
      inherit (lib.strings) escapeShellArg optionalString;
      inherit (lib) types;

      cfg = config.services.parasail;
      parasailBin = getExe cfg.package;

      toggleScript = pkgs.writeShellScriptBin "parasail-toggle" ''
        set -euo pipefail
        runtime_dir="''${XDG_RUNTIME_DIR:-/run/user/$(${getExe' pkgs.coreutils "id"} -u)}"
        state_dir="$runtime_dir/parasail"
        sock="''${PARASAIL_HUD_SOCKET:-$state_dir/hud.sock}"

        if [ -S "$sock" ] && ${parasailBin} ctl stop >/dev/null 2>&1; then
          exit 0
        fi
        ${getExe' pkgs.coreutils "mkdir"} -p -m 0700 "$state_dir"
        ${optionalString (cfg.geminiKeyFile != null) ''
          export GEMINI_API_KEY_FILE=${escapeShellArg cfg.geminiKeyFile}
          if [ -z "''${GEMINI_API_KEY:-}" ] && [ -r "$GEMINI_API_KEY_FILE" ]; then
            GEMINI_API_KEY="$(${getExe' pkgs.coreutils "tr"} -d '\r\n' < "$GEMINI_API_KEY_FILE")"
            export GEMINI_API_KEY
          fi
        ''}
        export RUST_LOG="''${RUST_LOG:-info}"
        exec ${parasailBin} run --mode guide --voice --driver ${escapeShellArg cfg.defaultDriver} "$@" >>"$state_dir/parasail.log" 2>&1
      '';
    in
    {
      options.services.parasail = {
        enable = mkEnableOption "Parasail real-time screen guide, driver, and headless MCP";

        package = mkOption {
          type = types.package;
          default = inputs.parasail.packages.${pkgs.stdenv.hostPlatform.system}.default;
          description = "Parasail package providing run, ctl, and mcp subcommands.";
        };

        user = mkOption {
          type = types.nullOr types.str;
          default = null;
          description = "Desktop user granted input-group access for physical takeover detection.";
        };

        defaultDriver = mkOption {
          type = types.str;
          default = "gemini-live";
          description = "Default brain driver passed by parasail-toggle.";
        };

        geminiKeyFile = mkOption {
          type = types.nullOr types.str;
          default = null;
          description = "Optional path to a Gemini API key file exported to parasail-toggle.";
        };

        bridgeHeadlessMcp = mkOption {
          type = types.bool;
          default = true;
          description = "Expose `parasail mcp` to Bridge against its headless Sway output only.";
        };

        togglePackage = mkOption {
          type = types.package;
          default = toggleScript;
          readOnly = true;
          description = "Wrapper script toggling an interactive Parasail Guide session.";
        };
      };

      config = {
        environment.systemPackages = mkIf cfg.enable [
          cfg.package
          cfg.togglePackage
        ];

        # Dedicated group for reading Parasail's Gemini API key (desktop user
        # and headless Bridge MCP only — never Suki).
        users.groups.parasail = mkIf cfg.enable {
          members =
            optionals (cfg.user != null) (singleton cfg.user)
            ++ optionals cfg.bridgeHeadlessMcp (singleton lib.ship.topology.seat.user);
        };

        # Physical mouse and keyboard takeover detection in Drive mode reads
        # /dev/input/event* directly; desktop already adds primaryUser to input,
        # and keeping the membership here covers alternate users as well.
        users.users = mkIf (cfg.enable && cfg.user != null) {
          ${cfg.user}.extraGroups = singleton "input";
        };
      };
    };
}
