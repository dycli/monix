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
  # The cloud providers on the host's key. Zen and Go share one key, read
  # from keyFile at each start so a rotated secret needs no activation
  # (OpenCode 2 ignores auth.json).
  providers =
    { keyFile }:
    {
      opencode.options.apiKey = "{file:${keyFile}}";
      opencode-go.options.apiKey = "{file:${keyFile}}";
    };
in
{
  inherit environment providers;

  # omp's models.yml: its built-in providers on the decrypted host keys. A
  # leading `!` makes omp read the key from the command's output at
  # request time, so no key enters the Nix store and a rotated secret
  # needs no activation. JSON is valid YAML.
  ompModels =
    {
      keyFile,
      commandcodeKeyFile ? null,
      mistralKeyFile ? null,
      local ? null,
    }:
    let
      keyFrom = file: "!cat ${file}";
    in
    lib.strings.toJSON {
      providers = {
        opencode-zen.apiKey = keyFrom keyFile;
        opencode-go.apiKey = keyFrom keyFile;
      }
      # omp 19.7.0 ships a native built-in commandcode provider with full
      # thinking ladders, vision flags, and /provider/v1/models discovery.
      // lib.attrsets.optionalAttrs (commandcodeKeyFile != null) {
        commandcode.apiKey = keyFrom commandcodeKeyFile;
      }
      // lib.attrsets.optionalAttrs (mistralKeyFile != null) {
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
    };

  # An opencode.json whose `local` provider is a llama-swap endpoint, beside
  # the cloud providers. The ai-sdk loader requires a non-empty apiKey;
  # llama-swap ignores it.
  config =
    {
      name,
      baseURL,
      models,
      keyFile,
      extraMcp ? { },
    }:
    {
      "$schema" = "https://opencode.ai/config.json";
      inherit lsp;
      mcp = mcp // extraMcp;
      permission = permissions;
      provider = providers { inherit keyFile; } // {
        local = {
          npm = "@ai-sdk/openai-compatible";
          inherit name models;
          options = {
            inherit baseURL;
            apiKey = "local";
          };
        };
      };
    };
}
