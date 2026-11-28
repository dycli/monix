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
  # The cloud providers on the host's keys. Zen and Go share one key,
  # read from keyFile at each start so a rotated secret needs no
  # activation (OpenCode 2 ignores auth.json). DeepSeek and abliteration.ai
  # read their own key files the same way.
  providers =
    {
      keyFile,
      deepseekKeyFile,
      abliterationKeyFile,
    }:
    {
      opencode.options.apiKey = "{file:${keyFile}}";
      opencode-go.options.apiKey = "{file:${keyFile}}";
      deepseek.options.apiKey = "{file:${deepseekKeyFile}}";
      # Not in OpenCode's catalog, so declared in full.
      abliteration = {
        npm = "@ai-sdk/openai-compatible";
        name = "abliteration.ai";
        models.abliterated-model.name = "Abliterated";
        options = {
          baseURL = "https://api.abliteration.ai/v1";
          apiKey = "{file:${abliterationKeyFile}}";
        };
      };
    };
in
{
  inherit environment providers;

  # omp's models.yml: its built-in providers on the keys OpenCode uses. A
  # leading `!` makes omp read the key from the command's output at
  # request time, so no key enters the Nix store and a rotated secret
  # needs no activation. JSON is valid YAML.
  ompModels =
    {
      keyFile,
      deepseekKeyFile,
      abliterationKeyFile,
      local ? null,
    }:
    let
      keyFrom = file: "!cat ${file}";
    in
    lib.strings.toJSON {
      providers = {
        deepseek.apiKey = keyFrom deepseekKeyFile;
        # Not in omp's built-in provider catalog, so declared in full.
        abliteration = {
          baseUrl = "https://api.abliteration.ai/v1";
          api = "openai-completions";
          apiKey = keyFrom abliterationKeyFile;
          models = [
            {
              id = "abliterated-model";
              name = "Abliterated";
            }
          ];
        };
        opencode-zen.apiKey = keyFrom keyFile;
        opencode-go.apiKey = keyFrom keyFile;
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
      deepseekKeyFile,
      abliterationKeyFile,
      extraMcp ? { },
    }:
    {
      "$schema" = "https://opencode.ai/config.json";
      inherit lsp;
      mcp = mcp // extraMcp;
      permission = permissions;
      provider = providers { inherit keyFile deepseekKeyFile abliterationKeyFile; } // {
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
