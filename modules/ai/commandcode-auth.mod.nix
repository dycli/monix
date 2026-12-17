# Command Code provider credential on every dev host. lib/opencode.nix and
# libri-core point at the decrypted file, so no key enters the Nix store.
{ self, ... }:
{
  flake.nixosModules.dev = self.nixosModules.commandcode-auth;

  flake.nixosModules.commandcode-auth =
    { config, lib, ... }:
    {
      # Readers of the key: the primary user here, the seat in its module.
      users.groups.commandcode-auth = { };
      users.users.${config.primaryUser}.extraGroups = lib.lists.singleton "commandcode-auth";

      secrets.commandcode-key = {
        file = ../../secrets/commandcode-key.age;
        group = "commandcode-auth";
        mode = "0440";
      };
    };

  flake.homeModules.dev = self.homeModules.commandcode-auth-env;
  flake.homeModules.commandcode-auth-env =
    {
      lib,
      osConfig ? null,
      ...
    }:
    let
      inherit (lib.modules) mkBefore mkIf;
      commandcodeKeyPath =
        if osConfig != null && osConfig ? secrets && osConfig.secrets ? commandcode-key then
          osConfig.secrets.commandcode-key.path
        else
          null;
    in
    {
      # Read the agenix secret at shell startup so the key never enters the Nix
      # store; users outside commandcode-auth silently skip it.
      programs.nushell.extraEnv = mkIf (commandcodeKeyPath != null) ''
        if ("${commandcodeKeyPath}" | path exists) { try { $env.COMMAND_CODE_API_KEY = (open --raw "${commandcodeKeyPath}" | str trim) } }
      '';

      programs.bash.initExtra = mkIf (commandcodeKeyPath != null) (mkBefore ''
        if [[ -r "${commandcodeKeyPath}" ]]; then
          export COMMAND_CODE_API_KEY="$(<"${commandcodeKeyPath}")"
        fi
      '');
    };
}
