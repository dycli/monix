# git + gh.
{ self, ... }:
{
  flake.homeModules.default = self.homeModules.git;
  flake.homeModules.git =
    { pkgs, ... }:
    {
      programs.git = {
        enable = true;
        # Minimal build: the perl/python porcelain is dead weight fleet-wide.
        package = pkgs.gitMinimal;

        settings = {
          user.name = "Dylan";
          user.email = "150181579+dycli@users.noreply.github.com";

          init.defaultBranch = "main";
          pull.rebase = true;
        };
      };

      programs.gh = {
        enable = true;
        gitCredentialHelper.enable = true;
      };
    };
}
