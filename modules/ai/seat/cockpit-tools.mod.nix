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
      inherit (lib.ship.topology) seat;

      hasBridgeCore =
        config ? libri && config.libri.assistants ? bridge && config.libri.assistants.bridge.enable;
      hasSearch = hasBridgeCore && (config.libri.assistants.bridge.addons.search.enable or false);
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
          (if hasSearch then "acta,search,ui" else "acta,ui")
        ];
      };
      searchServer = {
        command = "/etc/profiles/per-user/${seat.user}/bin/libri-search";
        args = [ ];
      };
    in
    mkIf hasBridgeCore {
      environment.etc."seat-mcp.toml".source = seatMcpToml;
      environment.systemPackages = singleton mcpExec;

      # Register the Code Mode router and direct search MCP in Codex and
      # OpenCode only (not `libri`, which already mounts its own MCP table and
      # must never recurse).
      seat.extraMcpServers.toolbox = {
        server = toolboxServer;
        agents = [
          "codex"
          "opencode"
        ];
      };
      seat.extraMcpServers.search = mkIf hasSearch {
        server = searchServer;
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
      inherit (lib.attrsets) mapAttrs' optionalAttrs;
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe;
      inherit (lib.strings) escapeShellArg toJSON;
      inherit (lib.ship.topology) seat;

      jq = getExe pkgs.jq;
      actaServer = osConfig.seat.mcpServers.acta;
      hasToolbox =
        osConfig ? libri && osConfig.libri.assistants ? bridge && osConfig.libri.assistants.bridge.enable;
      hasSearch = hasToolbox && (osConfig.libri.assistants.bridge.addons.search.enable or false);
      mcpExec = inputs.libri.packages.${pkgs.stdenv.hostPlatform.system}.mcp-exec;

      toolboxEntry = {
        command = getExe mcpExec;
        args = [
          "--config"
          "/etc/seat-mcp.toml"
          "--exclude"
          (if hasSearch then "acta,search,ui" else "acta,ui")
        ];
      };

      searchEntry = {
        command = "/etc/profiles/per-user/${seat.user}/bin/libri-search";
        args = [ ];
      };

      standaloneMcp = {
        # Scope omp's shared MCP daemon per memory/profile/pane so stateful
        # `acta mcp` (`ACTA_MEMORY` + `memory_use`) never leaks across
        # concurrent omp sessions. Bare VAR names pass through when set and
        # stay literal (failing valid_name -> fallback) when unset.
        acta = actaServer // {
          env = (actaServer.env or { }) // {
            ACTA_MEMORY = "ACTA_MEMORY";
            D2_SESSION = "D2_SESSION";
            TERN_PANE = "TERN_PANE";
          };
        };
      }
      // optionalAttrs hasSearch {
        search = searchEntry // {
          type = "stdio";
        };
      }
      // optionalAttrs hasToolbox {
        toolbox = toolboxEntry // {
          type = "stdio";
        };
      };

      agyMcp = {
        acta = {
          inherit (actaServer) command args;
        };
      }
      // optionalAttrs hasSearch {
        search = searchEntry;
      }
      // optionalAttrs hasToolbox {
        toolbox = toolboxEntry;
      };

      waterToolsRuleBody = ''
        # Water tools

        - **`stoa` (coordination bus & swarm board — `toolbox` MCP or `stoa` CLI):** Default for cross-profile handoffs, shared swarm lanes, locks, verification, and reviews. Use `stoa.post` / `stoa.feed` / `stoa.board` for shared swarm threads (`@name` or `@all` auto-wakes workers non-blocking with their unread delta; `board` handles roster/state/status + stall checks). Use `stoa.put` (with `dedup_key`, typed file `artifacts` for drift hashing, and `ring: ["<profile>"]`, `urgent: false`) for durable tasks/handoffs without interrupting a live session (`urgent: true` only for real escalations), `stoa.get(handoff_for="<profile>")` to check incoming handoffs, `lease`/`with-lease` for contended locks (`deploy:water`, `repo-main:<repo>`), `stoa.verify` for deterministic oracles, and `stoa.review` for producer-blind cross-harness reviews.
        - **`acta` (verbatim memory — direct MCP or `acta` CLI):** Full conversation archive across all harnesses (`recall`, `open`, `around`, `day`, `timeline`, `grep`, `recent`, `memory_use`, `memory_move`).
        - **`wiki` (Obsidian vault — `toolbox` MCP):** Durable curated notes for people, projects, decisions, and `worldbuilding/`. Keep long-lived reference knowledge here rather than relying only on transcripts.
        - **`d2` (profile/harness/swarm manager — CLI):** Manage profiles, switch harnesses, schedule jobs (`d2 ls`, `d2 switch`, `d2 send`, `d2 cron`), and run cross-harness swarms (`d2 swarm add <lane> <name> [-H agy|claude|codex|omp] [--cwd <dir>] [--worktree] [--brief "..."]`, `d2 swarm status <lane>`, `d2 swarm land <lane> <name>`, `d2 swarm kill <lane> <name|--all>`). Use `d2 swarm` (with `--worktree` for parallel writers) when a job splits into 2+ independent tracks or benefits from mixed harnesses—not for small single-track tasks. Prefer `stoa.put` or `stoa.post` over raw `d2 send`.
        - **`toolbox` (Code Mode MCP):** Gateway to downstream MCP servers (`search`, `describe`, `call`, `execute`), including `stoa`, `wiki`, `browse`, `chute`, `hob`, `cloudflare`, `fastmail`, `money`, `news`, `learn`, `grokbot`, and `parasail`.
      '';
      waterToolsRuleFile = pkgs.writeText "water-tools.md" waterToolsRuleBody;
      agyWaterToolsRuleFile = pkgs.writeText "agy-water-tools.md" ''
        ---
        trigger: always_on
        ---
        ${waterToolsRuleBody}
      '';

      webSearchRuleBody = ''
        # Web search

        Prefer the `search` MCP server (`web_search`, `web_fetch`, and `x_search`) over built-in harness web search. Pick the tool/engine that fits the query:
        - `parallel` (default): general web search and `web_fetch` (dense excerpts aimed at the objective).
        - `exa`: search by meaning (papers, companies, people, niche pages).
        - `brave`: independent keyword index (exact phrases, verbatim error strings, fresh news).
        - `x_search`: live X discourse, breaking news, hardware/AI leaks, developer reactions, or specific accounts.
      '';
      ompWebSearchRuleBody = ''
        # Web search

        Use built-in `web_search` and `read` for general web search and page reads (backed by `omp pass` Parallel; do not use the `search` MCP server's `parallel` engine from `omp`). Use the `search` MCP server when a specific engine fits better:
        - `exa`: search by meaning (papers, companies, people, niche pages).
        - `brave`: independent keyword index (exact phrases, verbatim error strings, fresh news).
        - `x_search`: live X discourse, breaking news, hardware/AI leaks, developer reactions, or specific accounts.
      '';
      webSearchRuleFile = pkgs.writeText "web-search.md" webSearchRuleBody;
      agyWebSearchRuleFile = pkgs.writeText "agy-web-search.md" ''
        ---
        trigger: always_on
        ---
        ${webSearchRuleBody}
      '';
      agentsMdFile = pkgs.writeText "AGENTS.md" "${lib.strings.optionalString hasSearch "${webSearchRuleBody}\n"}${waterToolsRuleBody}";
      ompAgentsMdFile = pkgs.writeText "omp-AGENTS.md" "${lib.strings.optionalString hasSearch "${ompWebSearchRuleBody}\n"}${waterToolsRuleBody}";

      memCommand = ''
        ---
        description: Switch this session's acta memory (main, researcher)
        argument-hint: "[memory]"
        ---
        Memory switcher. Target: "$ARGUMENTS".

        - If a memory name is given, call the `acta` tool `memory_use` with that name now, then reply in one concise line confirming the active memory.
        - If none is given, state the current memory and list available memories (`acta memories`). Do nothing else.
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
          # Standalone omp MCP config: hippo2 + search direct + Code Mode toolbox router.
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

      # Materialize Nix-generated skills and standalone rules as regular files
      # under `$HOME` instead of `/nix/store` symlinks so harnesses with
      # workspace/home read guards (e.g. Antigravity in Tern) never prompt about
      # reading `../../nix/store/...`.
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
          copy_file ${agyWaterToolsRuleFile} "$HOME/.agents/rules/water-tools.md"
          copy_file ${waterToolsRuleFile} "$HOME/.claude/rules/water-tools.md"
          copy_file ${agentsMdFile} "$HOME/.codex/AGENTS.md"
          copy_file ${agentsMdFile} "$HOME/.config/opencode/AGENTS.md"
          copy_file ${ompAgentsMdFile} "$HOME/.omp/agent/AGENTS.md"
          ${lib.strings.optionalString hasSearch ''
            copy_file ${agyWebSearchRuleFile} "$HOME/.agents/rules/web-search.md"
            copy_file ${webSearchRuleFile} "$HOME/.claude/rules/web-search.md"
          ''}
        fi
      '';

      # Merge the Code Mode `toolbox` (and direct `search`) servers into Claude
      # Code's ~/.claude.json alongside `hippo2` (ignored by Libri Core, which
      # uses --strict-mcp-config).
      home.activation.cockpitToolboxClaude = lib.hm.dag.entryAfter (singleton "hippo2Servers") (
        lib.strings.optionalString hasToolbox ''
          file="$HOME/.claude.json"
          entries=${
            escapeShellArg (
              toJSON (
                {
                  toolbox = toolboxEntry // {
                    type = "stdio";
                  };
                }
                // optionalAttrs hasSearch {
                  search = searchEntry // {
                    type = "stdio";
                  };
                }
              )
            )
          }
          current=$(cat "$file" 2>/dev/null || printf '{}')
          if ! printf '%s' "$current" | ${jq} -e --argjson s "$entries" '(.mcpServers // {}) as $m | ($s | to_entries | all($m[.key] == .value))' >/dev/null; then
            next=$(printf '%s' "$current" | ${jq} --argjson s "$entries" '.mcpServers = ((.mcpServers // {}) + $s)') || exit 1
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
