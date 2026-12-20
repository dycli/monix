# The interactive shell, applied on every host: nushell's configuration and the
# bash re-exec that lands every interactive login in nu. $SHELL stays bash so
# scripts and tools that shell out are unaffected — the re-exec runs in bash's
# interactive init, so `ssh host` lands in nu while `ssh host 'cmd'` does not,
# and ghostty (which launches the login shell) enters nu the same way.
{ self, ... }:
let
  # nu inherits SHIP_NU, so a bash or zsh launched from within nu stays put.
  # Skip non-tty / env-capture shells (e.g. Tern's `$SHELL -l -i -c` probe with
  # TERN_ENV_CAPTURE=1 and /dev/null stdin) so `-c` completes cleanly.
  enterNushell = ''
    if [[ $- == *i* ]] && [[ -t 0 ]] && [[ -z "''${TERN_ENV_CAPTURE:-}" ]] && [[ -z "''${SHIP_NU:-}" ]] && command -v nu >/dev/null 2>&1; then
      export SHIP_NU=1
      exec nu
    fi
  '';
in
{
  flake.homeModules.default = self.homeModules.nushell;
  flake.homeModules.nushell =
    {
      config,
      osConfig,
      pkgs,
      ...
    }:
    {
      programs.bash = {
        enable = true;
        initExtra = enterNushell;
      };

      # Completion backends for the carapace bridges named in
      # CARAPACE_BRIDGES below, not login shells.
      home.packages = [
        pkgs.fish
        pkgs.zsh
      ];

      programs.carapace.enable = true;

      programs.zoxide = {
        enable = true;
        options = [
          "--cmd"
          "cd"
        ];
      };

      programs.nushell = {
        enable = true;
        # The pre-26.11 behaviour, kept: nushell does not source
        # home.sessionVariables itself.
        loadSessionVariables = false;
        # Direct `nu -l` launches (e.g. Tern panes from systemd's tern-remote)
        # bypass bash's /etc/profile, so ensure NixOS user and system bins are
        # always on PATH with /run/wrappers/bin first for setuid wrappers.
        extraEnv = ''
          let ship_paths = [
            "/run/wrappers/bin"
            $"($nu.home-dir)/.local/bin"
            $"($nu.home-dir)/.nix-profile/bin"
            "/etc/profiles/per-user/${config.home.username}/bin"
            "/run/current-system/sw/bin"
            "/nix/var/nix/profiles/default/bin"
          ] | where {|p| $p | path exists }
          $env.PATH = ($ship_paths ++ $env.PATH | uniq)
        '';
        extraConfig = ''
          $env.config.show_banner = false

          # Mode lives in the cursor: line = insert, block = normal.
          $env.config.edit_mode = "vi"
          $env.config.cursor_shape.emacs = "line"
          $env.config.cursor_shape.vi_insert = "line"
          $env.config.cursor_shape.vi_normal = "block"

          $env.config.history.file_format = "sqlite"
          $env.config.history.max_size = 1_000_000

          # Match anywhere in the word, not just the prefix.
          $env.config.completions.algorithm = "substring"

          $env.CARAPACE_BRIDGES = "zsh,fish,bash"

          def ship-prompt-path []: nothing -> string {
            let home = ($nu.home-dir | path expand)
            let cwd = ($env.PWD | path expand)
            if $cwd == $home {
              "~"
            } else if ($cwd | str starts-with $"($home)/") {
              $cwd | str replace $home "~"
            } else {
              $cwd
            }
          }

          $env.PROMPT_COMMAND = {||
            $"(ansi green)${config.home.username}@${osConfig.networking.hostName}(ansi reset) (ansi blue)(ship-prompt-path)(ansi reset)"
          }

          # Badges for the command that just ran: nonzero exit code in
          # red, duration once it exceeds 2s.
          $env.PROMPT_COMMAND_RIGHT = {||
            let code = $env.LAST_EXIT_CODE | into int
            let duration = ($env.CMD_DURATION_MS | into int) * 1ms
            [
              (if $code != 0 { $"(ansi red_bold)($code)(ansi reset)" })
              (if $duration > 2sec { $"(ansi magenta)($duration)(ansi reset)" })
            ] | compact | str join " "
          }

          # Past prompts dim once their command has run; badges stay.
          $env.TRANSIENT_PROMPT_COMMAND = {||
            $"(ansi dark_gray)${config.home.username}@${osConfig.networking.hostName} (ship-prompt-path)(ansi reset)"
          }
          $env.TRANSIENT_PROMPT_COMMAND_RIGHT = $env.PROMPT_COMMAND_RIGHT

          alias la = ls --all
          alias ll = ls --long
          alias lla = ls --long --all

          # File operations narrate what they did. rm deliberately does
          # not default --recursive.
          alias cp = cp --recursive --verbose --progress
          alias mv = mv --verbose
          alias rm = rm --verbose

          # Create a directory and cd into it.
          def --env mc [path: path]: nothing -> nothing {
            mkdir $path
            cd $path
          }

          # Ctrl+Alt+C: copy the commandline as a syntax-highlighted
          # ```ansi code block (chat-ready), over OSC 52 so it also
          # works through SSH. Highlighting uses stock colors — custom
          # themes bloat the escape codes past chat size limits.
          use std/clip

          def ship-copy-commandline []: nothing -> nothing {
            let line = commandline
            $env.config.color_config = {}
            [
              "```ansi"
              ($line | nu-highlight)
              "```"
            ]
            | str join (char newline)
            | clip copy52 --ansi
          }

          $env.config.keybindings ++= [
            {
              name: copy_commandline
              modifier: control_alt
              keycode: char_c
              mode: [ emacs vi_insert vi_normal ]
              event: {
                send: executehostcommand
                cmd: "ship-copy-commandline"
              }
            }
          ]
        '';
      };
    };

  # macOS logs in to zsh, and nix-darwin would claim /etc/zshrc, /etc/zprofile,
  # /etc/zshenv and /etc/bashrc for its environment and prompt. A Mac may be
  # shared, so those files stay macOS's own (plus the Nix installer's profile
  # lines), and the primary user's own zsh files load nix-darwin's
  # environment instead: the system and per-user profiles on PATH, and its
  # variables. The guard is the one nix-darwin's /etc/zshenv uses.
  flake.darwinModules.default = self.darwinModules.nushell-darwin;
  flake.darwinModules.nushell-darwin =
    { config, ... }:
    {
      programs.zsh.enable = false;
      programs.bash.enable = false;

      home-manager.users.${config.primaryUser}.programs.zsh = {
        enable = true;
        envExtra = ''
          if [ -z "''${__NIX_DARWIN_SET_ENVIRONMENT_DONE-}" ]; then
            . ${config.system.build.setEnvironment}
          fi
        '';
        # macOS's /etc/zprofile runs path_helper, which moves its own
        # directories ahead of Nix's (Apple's git before the profile's), so
        # a login shell puts the system path back in front.
        profileExtra = ''
          export PATH=${config.environment.systemPath}:$PATH
          typeset -U path
        '';
        initContent = enterNushell;
      };
    };
}
