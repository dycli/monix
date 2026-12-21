# direnv with nix-direnv; shell hooks come from home-manager's
# enable*Integration defaults except nushell, where home-manager's
# `e> /dev/stderr` opens /proc/self/fd/2 and fails with EACCES under `su`
# (when the PTY is owned by the original user).
{ self, ... }:
{
  flake.homeModules.default = self.homeModules.direnv;
  flake.homeModules.direnv =
    { config, lib, ... }:
    let
      inherit (lib.meta) getExe;
      direnvBin = getExe config.programs.direnv.package;
    in
    {
      programs.direnv = {
        enable = true;
        nix-direnv.enable = true;
        enableNushellIntegration = false;
      };

      programs.nushell.extraConfig = ''
        $env.config = ($env.config? | default {})
        $env.config.hooks = ($env.config.hooks? | default {})
        $env.config.hooks.pre_prompt = (
          $env.config.hooks.pre_prompt?
          | default []
          | append {||
            let res = (${direnvBin} export json | complete)
            if ($res.stderr | is-not-empty) {
              print --stderr --no-newline $res.stderr
            }
            if ($res.stdout | str trim | is-empty) {
              return
            }
            let direnv = ($res.stdout | from json --strict | default {})

            for key in ($direnv | columns) {
              if ($direnv | get $key) == null {
                hide-env --ignore-errors $key
              }
            }

            $direnv
            | items {|key, value|
              let value = do (
                {
                  "PATH": {
                    from_string: {|s| $s | split row (char esep) | path expand --no-symlink }
                    to_string: {|v| $v | path expand --no-symlink | str join (char esep) }
                  }
                }
                | merge ($env.ENV_CONVERSIONS? | default {})
                | get ([[value, optional, insensitive]; [$key, true, true] [from_string, true, false]] | into cell-path)
                | if ($in | is-empty) { {|x| $x} } else { $in }
              ) $value
              return [ $key $value ]
            }
            | where {|pair| $pair.1 != null }
            | into record
            | load-env
          }
        )
      '';
    };
}
