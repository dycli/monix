lib:
let
  inherit (lib.lists) singleton;

  environment = {
    OPENCODE_DISABLE_LSP_DOWNLOAD = "true";
    OPENCODE_ENABLE_EXA = "1";
    OPENCODE_EXPERIMENTAL_LSP_TOOL = "true";
  };

  lsp = {
    nixd.command = singleton "nixd";
    rust.command = singleton "rust-analyzer";
  };

  mcp.context7 = {
    type = "remote";
    url = "https://mcp.context7.com/mcp";
    enabled = true;
  };

  permissions = {
    "context7_*" = "allow";
    lsp = "allow";
    websearch = "allow";
  };
in
{
  inherit environment;

  # omp's models.yml: built-in providers on decrypted host keys plus local
  # inference. A leading `!` makes omp read the key from the command's output
  # at request time, so no key enters the Nix store and a rotated secret needs
  # no activation. JSON is valid YAML.
  ompModels =
    {
      mistralKeyFile ? null,
      local ? null,
      providerIcons ? { },
    }:
    let
      keyFrom = file: "!cat ${file}";
    in
    lib.strings.toJSON (
      {
        providers =
          lib.attrsets.optionalAttrs (mistralKeyFile != null) {
            mistral.apiKey = keyFrom mistralKeyFile;
          }
          # A llama-swap endpoint, `{ baseURL, models }`, its models in omp's
          # shape (inference.ompModels). llama-swap ignores the key, which omp
          # requires.
          // lib.attrsets.optionalAttrs (local != null && local.models != [ ]) {
            local = {
              baseUrl = local.baseURL;
              api = "openai-completions";
              apiKey = "local";
              inherit (local) models;
            };
          };
      }
      // lib.attrsets.optionalAttrs (providerIcons != { }) {
        inherit providerIcons;
      }
    );

  # An opencode.json whose `local` provider is a llama-swap endpoint.
  # The ai-sdk loader requires a non-empty apiKey; llama-swap ignores it.
  config =
    {
      name,
      baseURL,
      models,
      extraMcp ? { },
    }:
    {
      "$schema" = "https://opencode.ai/config.json";
      inherit lsp;
      mcp = mcp // extraMcp;
      permission = permissions;
      provider.local = {
        npm = "@ai-sdk/openai-compatible";
        inherit name models;
        options = {
          inherit baseURL;
          apiKey = "local";
        };
      };
    };
}
