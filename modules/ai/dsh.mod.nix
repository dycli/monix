# DeepSeek Harness (dsh): install the CLI and disable default telemetry and
# session-log upload.
{ self, lib, ... }:
{
  flake.homeModules.dev = self.homeModules.dsh;
  flake.homeModules.dsh =
    { pkgs, ... }:
    {
      home.packages = lib.lists.singleton pkgs.dsh;

      home.sessionVariables = {
        DSH_TELEMETRY_MODE = "DISABLED";
        DSH_TELEMETRY_DISABLED = "1";
      };

      home.file.".dsh/cordis.patch.yml" = {
        force = true;
        text = ''
          - op: patch
            id: session-log-deepseek
            disabled: true
        '';
      };
    };
}
