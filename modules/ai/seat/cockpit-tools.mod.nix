# Lightweight cross-harness MCP (Code Mode via `libri-mcp-exec`), shared
# skills (`~/.agents/skills/` + `~/.claude/skills/`), and mid-session memory
# switching (`/mem <name>`) for standalone CLIs in Tern (`omp`, `claude`,
# `codex`, `agy`, `opencode`) running alongside Libri Core.
{
  inputs,
  self,
  ...
}:
{
  flake.nixosModules.seat = self.nixosModules.cockpitTools;
  flake.nixosModules.cockpitTools =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe;
      inherit (lib.modules) mkIf;

      hasBridgeCore =
        config ? libri && config.libri.assistants ? bridge && config.libri.assistants.bridge.enable;
      mcpExec = inputs.libri.packages.${pkgs.stdenv.hostPlatform.system}.mcp-exec;
      seatMcpToml = pkgs.runCommand "seat-mcp.toml" { } ''
        # Reuse Libri Core's rendered MCP table without duplicating definitions.
        # Outside Libri Core, `libri-connect` servers (e.g. fastmail) cannot ask
        # the core for approvals, so flip LIBRI_ASK to `none` and let the CLI /
        # Tern approval UI gate tool calls directly.
        sed 's/^LIBRI_ASK = "core"$/LIBRI_ASK = "none"/' \
          ${config.environment.etc."libri-core/libri.toml".source} > "$out"
      '';
      toolboxServer = {
        command = getExe mcpExec;
        args = [
          "--config"
          "/etc/seat-mcp.toml"
          "--exclude"
          "hippo2,ui"
        ];
      };
    in
    mkIf hasBridgeCore {
      environment.etc."seat-mcp.toml".source = seatMcpToml;
      environment.systemPackages = singleton mcpExec;

      # Register the Code Mode router in Codex and OpenCode only (not `libri`,
      # which already mounts its own MCP table and must never recurse).
      seat.extraMcpServers.toolbox = {
        server = toolboxServer;
        agents = [
          "codex"
          "opencode"
        ];
      };
    };

  flake.homeModules.cockpit =
    {
      config,
      lib,
      osConfig,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) mapAttrs';
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe;
      inherit (lib.strings) escapeShellArg toJSON;
      inherit (lib.ship.topology) seat;

      jq = getExe pkgs.jq;
      hippoServer = osConfig.seat.mcpServers.hippo2;
      hasToolbox =
        osConfig ? libri && osConfig.libri.assistants ? bridge && osConfig.libri.assistants.bridge.enable;
      mcpExec = inputs.libri.packages.${pkgs.stdenv.hostPlatform.system}.mcp-exec;

      toolboxEntry = {
        command = getExe mcpExec;
        args = [
          "--config"
          "/etc/seat-mcp.toml"
          "--exclude"
          "hippo2,ui"
        ];
      };

      standaloneMcp = {
        hippo2 = hippoServer;
      }
      // lib.attrsets.optionalAttrs hasToolbox {
        toolbox = toolboxEntry // {
          type = "stdio";
        };
      };

      agyMcp = {
        hippo2 = {
          inherit (hippoServer) command args;
        };
      }
      // lib.attrsets.optionalAttrs hasToolbox {
        toolbox = toolboxEntry;
      };

      memCommand = ''
        ---
        description: Switch this session's hippo2 memory (main, researcher)
        argument-hint: "[memory]"
        ---
        Memory switcher. Target: "$ARGUMENTS".

        - If a memory name is given, call the `hippo2` tool `memory_use` with that name now, then reply in one concise line confirming the active memory.
        - If none is given, state the current memory and list available memories (`hippo2 memories`). Do nothing else.
      '';

      # Out-of-store symlinks for user-owned skills that already live inside
      # `/home/bridge` (no `/nix/store` path escape for harness sandboxes).
      userSkills = {
        director = "${seat.home}/.config/libri-core/skills/director";
        genealogy-researcher = "${seat.home}/.config/libri-core/skills/genealogy-researcher";
        socratic-tutor = "${seat.home}/.config/libri-core/skills/socratic-tutor";
      };

      agentSkillLinks =
        userSkills
        |> mapAttrs' (
          name: target: {
            name = ".agents/skills/${name}";
            value.source = config.lib.file.mkOutOfStoreSymlink target;
          }
        );

      claudeSkillLinks =
        userSkills
        |> mapAttrs' (
          name: target: {
            name = ".claude/skills/${name}";
            value.source = config.lib.file.mkOutOfStoreSymlink target;
          }
        );
    in
    {
      home.file =
        agentSkillLinks
        // claudeSkillLinks
        // {
          # Standalone omp MCP config: hippo2 direct + Code Mode toolbox router.
          ".omp/agent/mcp.json" = {
            force = true;
            text = toJSON { mcpServers = standaloneMcp; };
          };

          # Standalone Antigravity (agy) global MCP config.
          ".gemini/config/mcp_config.json" = {
            force = true;
            text = toJSON { mcpServers = agyMcp; };
          };

          # Mid-session /mem slash command across every CLI.
          ".omp/agent/commands/mem.md".text = memCommand;
          ".claude/commands/mem.md".text = memCommand;
          ".codex/prompts/mem.md".text = memCommand;
          ".config/opencode/commands/mem.md".text = memCommand;
        };

      # Materialize Nix-generated skills as regular files under `$HOME`
      # instead of `/nix/store` symlinks so harnesses with workspace/home read
      # guards (e.g. Antigravity in Tern) never prompt about reading
      # `../../nix/store/...`.
      home.activation.cockpitFiles = lib.hm.dag.entryAfter (singleton "writeBoundary") ''
        if [[ ! -v DRY_RUN ]]; then
          copy_file() {
            local src=$1 dst=$2
            mkdir -p "$(dirname "$dst")"
            rm -f "$dst"
            install -m 0644 "$src" "$dst"
          }
          for base in "$HOME/.agents/skills" "$HOME/.claude/skills"; do
            if [ -L "$base/canvi" ]; then rm -f "$base/canvi"; fi
            rm -rf "$base/profile"
            if [ -r /etc/libri-core/skills/canvi/SKILL.md ]; then
              copy_file /etc/libri-core/skills/canvi/SKILL.md "$base/canvi/SKILL.md"
            fi
          done
          rm -rf "$HOME/.config/profiles"
        fi
      '';

      # Merge the Code Mode `toolbox` server into Claude Code's ~/.claude.json
      # alongside `hippo2` (ignored by Libri Core, which uses --strict-mcp-config).
      home.activation.cockpitToolboxClaude = lib.hm.dag.entryAfter (singleton "hippo2Servers") (
        lib.strings.optionalString hasToolbox ''
          file="$HOME/.claude.json"
          entry=${escapeShellArg (toJSON (toolboxEntry // { type = "stdio"; }))}
          current=$(cat "$file" 2>/dev/null || printf '{}')
          if ! printf '%s' "$current" | ${jq} -e --argjson s "$entry" '.mcpServers.toolbox == $s' >/dev/null; then
            next=$(printf '%s' "$current" | ${jq} --argjson s "$entry" '.mcpServers.toolbox = $s') || exit 1
            if [[ ! -v DRY_RUN ]]; then
              mkdir -p "$(dirname "$file")"
              (umask 077 && printf '%s\n' "$next" > "$file.toolbox")
              if [ -e "$file" ]; then chmod --reference="$file" "$file.toolbox"; fi
              mv "$file.toolbox" "$file"
            fi
          fi
        ''
      );
    };
}
