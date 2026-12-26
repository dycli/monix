# acta: the seat's verbatim memory daemon. One service, running as the seat,
# reads every harness's session logs (Claude Code, Codex, omp, OpenCode, Muse
# and Libri) and files each message word for word into a named memory; every
# harness reads the memories through `acta mcp`, a server in the seat's shared
# list (seat.mod.nix).
# Design: github.com/dycli/acta, README.
{ inputs, self, ... }:
{
  # Claude Code and Muse keep their servers in files they also rewrite
  # themselves, so the entry is merged in at activation; omp reads a file of
  # servers alone. Libri's turns pass the shared list on their own.
  flake.homeModules.cockpit =
    {
      lib,
      osConfig,
      pkgs,
      ...
    }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.strings) escapeShellArg toJSON;

      server = osConfig.seat.mcpServers.acta;
      jq = lib.meta.getExe pkgs.jq;

      # `/memory NAME` at a terminal: switches the session's memory by
      # acta's memory_use, as Libri's /memory switches a chat's. Each
      # harness reads Markdown commands with `description` front matter and
      # `$ARGUMENTS` from its own folder; Codex lists it as /prompts:memory.
      # omp has a /memory of its own, so it gets none; Pi has no acta.
      memoryCommand = ''
        ---
        description: Switch this session's memory (main, researcher)
        argument-hint: "[memory]"
        ---
        Memory command. If a memory is named here: "$ARGUMENTS", call the
        acta tool `memory_use` with that name now, then say in one line which
        memory this session now reads and files to. If none is named, say in one
        line which memory this session is on, and name the others acta has
        (`acta memories` lists them). Do nothing else.
      '';
    in
    {
      home.file.".claude/commands/memory.md".text = memoryCommand;
      home.file.".config/opencode/commands/memory.md".text = memoryCommand;
      home.file.".codex/prompts/memory.md".text = memoryCommand;

      home.activation.actaServers = lib.hm.dag.entryAfter (singleton "writeBoundary") ''
        actaServer() {
          local file=$1 entry=$2 empty=$3 current next
          current=$(cat "$file" 2>/dev/null || printf '%s' "$empty")
          if printf '%s' "$current" | ${jq} -e --argjson s "$entry" '.mcpServers.acta == $s and (.mcpServers | has("hippo2") | not)' >/dev/null; then
            return 0
          fi
          next=$(printf '%s' "$current" | ${jq} --argjson s "$entry" '.mcpServers.acta = $s | del(.mcpServers.hippo2)') || return 1
          if [[ -v DRY_RUN ]]; then
            echo "would set acta in $file"
            return 0
          fi
          mkdir -p "$(dirname "$file")"
          (umask 077 && printf '%s\n' "$next" > "$file.acta")
          if [ -e "$file" ]; then chmod --reference="$file" "$file.acta"; fi
          mv "$file.acta" "$file"
        }
        actaServer "$HOME/.claude.json" ${escapeShellArg (toJSON server)} '{}'
        actaServer "''${XDG_CONFIG_HOME:-$HOME/.config}/muse/settings.json" ${
          escapeShellArg (
            toJSON (
              server
              // {
                env = { };
                # A server that fails to start never blocks Muse.
                mode = "optional";
              }
            )
          )
        } '{"schema_version": 1}'
      '';
    };

  flake.nixosModules.seat = self.nixosModules.acta;
  flake.nixosModules.acta =
    { lib, pkgs, ... }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.ship.topology) seat;
      migrateLegacy = pkgs.writeShellScript "acta-migrate-hippo2" ''
        set -euo pipefail
        if [ -f /srv/storage/hippo2/state.db ] && [ ! -e ${seat.acta}/state.db ]; then
          ${pkgs.coreutils}/bin/cp -a /srv/storage/hippo2/. ${seat.acta}/
          ${pkgs.coreutils}/bin/chown -R ${seat.user}:acta ${seat.acta}
          ${pkgs.coreutils}/bin/chmod 2750 ${seat.acta}
          if [ -d ${seat.acta}/memories ]; then
            ${pkgs.coreutils}/bin/chmod 2750 ${seat.acta}/memories
          fi
        fi
      '';
    in
    {
      imports = singleton inputs.acta.nixosModules.default;

      # acta is the only memory: Codex's own stays off.
      seat.codexConfig.features.memories = false;

      services.acta = {
        enable = true;
        inherit (seat) user;
        dataDir = seat.acta;
      };

      systemd.services.acta.unitConfig.RequiresMountsFor = [
        "/srv/storage"
        seat.home
      ];
      # SQLite needs a live database's WAL index writable even to read it.
      systemd.services.acta.serviceConfig = {
        ExecStartPre = singleton "+${migrateLegacy}";
        ReadWritePaths = singleton "-${seat.home}/.local/share/opencode";
      };

      # The seat's Libri core (modules/ai/libri/), followed through its event log
      # on a read-only credential; acta leaves the core unread until the
      # token file exists (`libri credential add acta --scope read`).
      systemd.services.acta.environment = {
        ACTA_LIBRI_CORE_SOCKET = "/run/libri-core/client.sock";
        ACTA_LIBRI_CORE_TOKEN_FILE = "${seat.acta}/libri-core.token";
      };
    };
}
