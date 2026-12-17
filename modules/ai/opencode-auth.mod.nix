# OpenCode's provider credential on every host with an OpenCode client:
# one shared key for Zen and Go. lib/opencode.nix points the config at the
# decrypted file, so no key enters the Nix store.
{ self, ... }:
{
  flake.nixosModules.dev = self.nixosModules.opencode-auth;

  flake.nixosModules.opencode-auth =
    { config, lib, ... }:
    {
      # Readers of the key: the primary user here, the seat in its module.
      users.groups.opencode-auth = { };
      users.users.${config.primaryUser}.extraGroups = lib.lists.singleton "opencode-auth";

      secrets.opencode-key = {
        file = ../../secrets/opencode-key.age;
        group = "opencode-auth";
        mode = "0440";
      };

      secrets.opencode-key-2 = {
        file = ../../secrets/opencode-key-2.age;
        group = "opencode-auth";
        mode = "0440";
      };
    };

  flake.homeModules.dev = self.homeModules.opencode-auth-env;
  flake.homeModules.opencode-auth-env =
    {
      lib,
      osConfig ? null,
      ...
    }:
    let
      inherit (lib.modules) mkBefore mkIf;
      opencodeKeyPath =
        if osConfig != null && osConfig ? secrets && osConfig.secrets ? opencode-key then
          osConfig.secrets.opencode-key.path
        else
          null;
    in
    {
      # Read the agenix secret at shell startup so the key never enters the Nix
      # store; users outside opencode-auth silently skip it.
      programs.nushell.extraEnv = mkIf (opencodeKeyPath != null) ''
        if ("${opencodeKeyPath}" | path exists) { try { $env.OPENCODE_API_KEY = (open --raw "${opencodeKeyPath}" | str trim) } }
      '';

      programs.bash.initExtra = mkIf (opencodeKeyPath != null) (mkBefore ''
        if [[ -r "${opencodeKeyPath}" ]]; then
          export OPENCODE_API_KEY="$(<"${opencodeKeyPath}")"
        fi
      '');
    };
}
