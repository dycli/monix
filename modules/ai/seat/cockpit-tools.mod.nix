# Lightweight cross-harness MCP (Code Mode via `libri-mcp-exec`), shared
# skills (`~/.agents/skills/` + `~/.claude/skills/`), and mid-session memory
# profiles (`/profile <name>`, `/mem <name>`) for standalone CLIs in Tern
# (`omp`, `claude`, `codex`, `agy`, `opencode`) running alongside Libri Core.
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

      profiles = {
        chat = ''
          # Profile: Chat
          - hippo2 memory: `main`
          - Focus: General daily assistant, quick questions, personal ops, and cross-domain coordination.
        '';
        build = ''
          # Profile: Build
          - hippo2 memory: `main`
          - Focus: Software & systems engineering across `~/ark/monix`, `~/ark/chute`, `~/ark/libri`, and `su.is` apps.
          - Verify real behavior end to end before claiming done; never revert uncommitted changes from concurrent sessions.
        '';
        admin = ''
          # Profile: Admin
          - hippo2 memory: `main`
          - Focus: Host operations (Water, Earth, Air, Metal), NixOS deploys (`switcharoo`), fleet updates, and wiki maintenance.
        '';
        search = ''
          # Profile: Search
          - hippo2 memory: `researcher`
          - Skill: read `~/.agents/skills/genealogy-researcher/SKILL.md` when working on family tree / archival research.
          - Focus: Archival genealogy research and primary-source verification.
        '';
        learn = ''
          # Profile: Learn
          - hippo2 memory: `tutor`
          - Skill: read `~/.agents/skills/socratic-tutor/SKILL.md`.
          - Focus: Socratic tutoring, WGU CS mastery, and `learn.su.is` FSRS spaced review — guide rather than handing out answers.
        '';
        post = ''
          # Profile: Post
          - hippo2 memory: `socials`
          - Focus: Social media strategy, X drafts, and publishing ideas. Never post externally without explicit confirmation.
        '';
        shop = ''
          # Profile: Shop
          - hippo2 memory: `shop`
          - Focus: Shopping watchlist, hardware/deal research, and domain renewals/drop monitoring (`dy.is`, etc.).
        '';
        scratch = ''
          # Profile: Scratch
          - hippo2 memory: `scratch`
          - Focus: Throwaway experiments, quick probes, and isolated tests kept out of `main` memory.
        '';
        jobs = ''
          # Profile: Jobs
          - hippo2 memory: `jobs`
          - Focus: Job search, applications, and career prep. Never submit or send external messages without explicit approval.
        '';
        director = ''
          # Profile: Director
          - hippo2 memory: `director`
          - Skill: read `~/.agents/skills/director/SKILL.md`.
          - Focus: Surreal AI short films, character bibles, shot lists, and visual continuity under `Director/` in the wiki.
        '';
      };

      profileCommand = ''
        ---
        description: Switch this session's memory and profile mid-chat (chat, build, admin, search, learn, post, shop, scratch, jobs, director)
        argument-hint: "[profile]"
        ---
        Profile switcher. Target: "$ARGUMENTS".

        - If no target is given, list the files in `~/.config/profiles/` and say in one line which `hippo2` memory this session is currently on (`hippo2 memories` lists all memories).
        - If a target is given:
          1. If `~/.config/profiles/<target>.md` exists, read it. Extract its `hippo2 memory` name (default to `<target>` if no profile file exists).
          2. Call `hippo2`'s `memory_use` tool with that memory name now so future recall and filing switch immediately.
          3. If the profile references a skill `SKILL.md`, read it and adopt the profile's focus and rules for the rest of this session.
          4. Reply in one concise line confirming the active profile and `hippo2` memory. Do nothing else.
      '';

      memCommand = ''
        ---
        description: Switch this session's hippo2 memory (main, tutor, researcher, shop, socials, scratch, jobs, director)
        argument-hint: "[memory]"
        ---
        Memory switcher. Target: "$ARGUMENTS".

        - If a memory name is given, call the `hippo2` tool `memory_use` with that name now, then reply in one concise line confirming the active memory.
        - If none is given, state the current memory and list available memories (`hippo2 memories`). Do nothing else.
      '';

      profileSkill = ''
        ---
        name: profile
        description: Switch the active session's hippo2 memory and working profile mid-chat (chat, build, admin, search, learn, post, shop, scratch, jobs, director). Use when asked to switch profiles or memories.
        ---
        # Profile & Memory Switcher

        Profiles (also in `~/.config/profiles/<name>.md`):

        | Profile | `hippo2` memory | Skill | Focus |
        | --- | --- | --- | --- |
        | `chat` | `main` | — | General daily assistant, personal ops, cross-domain coordination |
        | `build` | `main` | — | Engineering across `~/ark/monix`, `~/ark/chute`, `~/ark/libri`, `su.is`; verify end to end |
        | `admin` | `main` | — | Host ops (Water, Earth, Air, Metal), `switcharoo`, fleet updates, wiki maintenance |
        | `search` | `researcher` | `~/.agents/skills/genealogy-researcher/SKILL.md` | Archival genealogy research and primary-source verification |
        | `learn` | `tutor` | `~/.agents/skills/socratic-tutor/SKILL.md` | Socratic tutoring, WGU CS mastery, `learn.su.is` FSRS spaced review |
        | `post` | `socials` | — | Social media drafts and publishing ideas; never post externally without approval |
        | `shop` | `shop` | — | Shopping watchlist, hardware/deal research, domain drop monitoring |
        | `scratch` | `scratch` | — | Throwaway experiments and isolated tests kept out of `main` |
        | `jobs` | `jobs` | — | Job search and career prep; never submit externally without approval |
        | `director` | `director` | `~/.agents/skills/director/SKILL.md` | Surreal AI short films, character bibles, shot lists under `Director/` |

        When asked to switch to a profile or `hippo2` memory:
        1. Look up the profile above (or read `~/.config/profiles/<name>.md` if it is a custom profile; default to using `<name>` as the memory name).
        2. Call `hippo2`'s `memory_use` tool with that memory name immediately so recall and transcript filing switch now.
        3. If the profile lists a skill `SKILL.md`, read and follow it for the rest of the session.
        4. Confirm in one concise line which profile and memory are now active.
      '';

      # Out-of-store symlinks for user-owned skills that already live inside
      # `/home/bridge` (no `/nix/store` path escape for harness sandboxes).
      userSkills = {
        director = "${seat.home}/.config/libri-core/skills/director";
        genealogy-researcher = "${seat.home}/.config/libri-core/skills/genealogy-researcher";
        socratic-tutor = "${seat.home}/.config/libri-core/skills/socratic-tutor";
      };

      profileSkillFile = pkgs.writeText "profile-SKILL.md" profileSkill;
      profileDir = pkgs.linkFarm "seat-profiles" (
        lib.attrsets.mapAttrsToList (name: text: {
          name = "${name}.md";
          path = pkgs.writeText "profile-${name}.md" text;
        }) profiles
      );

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

          # Mid-session /profile and /mem slash commands across every CLI.
          ".omp/agent/commands/profile.md".text = profileCommand;
          ".omp/agent/commands/mem.md".text = memCommand;
          ".claude/commands/profile.md".text = profileCommand;
          ".claude/commands/mem.md".text = memCommand;
          ".codex/prompts/profile.md".text = profileCommand;
          ".codex/prompts/mem.md".text = memCommand;
          ".config/opencode/commands/profile.md".text = profileCommand;
          ".config/opencode/commands/mem.md".text = memCommand;
        };

      # Materialize Nix-generated skills and profile specs as regular files
      # under `$HOME` instead of `/nix/store` symlinks so harnesses with
      # workspace/home read guards (e.g. Antigravity in Tern) never prompt
      # about reading `../../nix/store/...`.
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
            copy_file ${escapeShellArg "${profileSkillFile}"} "$base/profile/SKILL.md"
            if [ -r /etc/libri-core/skills/canvi/SKILL.md ]; then
              copy_file /etc/libri-core/skills/canvi/SKILL.md "$base/canvi/SKILL.md"
            fi
          done
          mkdir -p "$HOME/.config/profiles"
          for src in ${escapeShellArg "${profileDir}"}/*.md; do
            copy_file "$src" "$HOME/.config/profiles/$(basename "$src")"
          done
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
