# DeepSeek Harness (dsh): install the CLI, disable default telemetry and
# session-log upload, expose OpenCode Go via llm-pi-ai, and pin the ACP
# profile default model.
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
          - op: patch
            id: llm-pi-ai
            config:
              providers:
                opencode-go:
                  apiKeyEnv: OPENCODE_API_KEY
                  displayName: OpenCode Go
          - op: patch
            id: acp
            config:
              provider: deepseek-official
              model: deepseek-flash
        '';
      };
    };
}
