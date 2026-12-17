# Mistral Vibe Pro provider credential on every dev host. lib/opencode.nix and
# libri-core point at the decrypted file, so no key enters the Nix store.
{ self, ... }:
{
  flake.nixosModules.dev = self.nixosModules.mistral-auth;

  flake.nixosModules.mistral-auth =
    { config, lib, ... }:
    {
      # Readers of the key: the primary user here, the seat in its module.
      users.groups.mistral-auth = { };
      users.users.${config.primaryUser}.extraGroups = lib.lists.singleton "mistral-auth";

      secrets.mistral-key = {
        file = ../../secrets/mistral-key.age;
        group = "mistral-auth";
        mode = "0440";
      };
    };

  flake.homeModules.dev = self.homeModules.mistral-auth-env;
  flake.homeModules.mistral-auth-env =
    {
      lib,
      osConfig ? null,
      ...
    }:
    let
      inherit (lib.modules) mkBefore mkIf;
      mistralKeyPath =
        if osConfig != null && osConfig ? secrets && osConfig.secrets ? mistral-key then
          osConfig.secrets.mistral-key.path
        else
          null;
    in
    {
      # Read the agenix secret at shell startup so the key never enters the Nix
      # store; users outside mistral-auth silently skip it.
      programs.nushell.extraEnv = mkIf (mistralKeyPath != null) ''
        if ("${mistralKeyPath}" | path exists) { try { $env.MISTRAL_API_KEY = (open --raw "${mistralKeyPath}" | str trim) } }
      '';

      programs.bash.initExtra = mkIf (mistralKeyPath != null) (mkBefore ''
        if [[ -r "${mistralKeyPath}" ]]; then
          export MISTRAL_API_KEY="$(<"${mistralKeyPath}")"
        fi
      '');
    };
}
