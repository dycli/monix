# llama.cpp served through llama-swap: one llama-server per model, spawned on
# demand and unloaded after `ttl` seconds idle, so an idle host holds no model
# RAM. Each GPU class has its catalog aspect; model weights stay with the
# importing host.
{ self, ... }:
let
  baseFlags = [
    "--flash-attn"
    "on"
    "--jinja"
  ];

  # MTP speculative decoding: the MTP tensors are embedded in the main GGUF,
  # so --spec-type selects that path with no separate draft model. -np > 1 is
  # unsupported with MTP.
  mtpFlags = [
    "--spec-type"
    "draft-mtp"
    "--spec-draft-n-max"
    "2"
    "-np"
    "1"
  ];
in
{
  flake.nixosModules.inference =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets)
        listToAttrs
        mapAttrs
        mapAttrsToList
        nameValuePair
        ;
      inherit (lib.lists) concatLists optionals singleton;
      inherit (lib.meta) getExe';
      inherit (lib.options) mkOption;
      inherit (lib.strings) concatStringsSep;
      inherit (lib) types;
      inherit (lib.ship) fences;

      cfg = config.inference;

      modelsDir = "/var/lib/models";

      # Workaround: nixpkgs llama-cpp 1.1.1 predates NemoChonk (PR #35028) and
      # built-in MTP (PR #35052); drop once nixpkgs bumps past 3ea58b12.
      llamaVkShadercSrc = pkgs.runCommand "llama-vk-shaderc-src" { } (
        let
          shaderc = pkgs.fetchurl {
            url = "https://codeload.github.com/google/shaderc/tar.gz/b64fd42c4a2a9d501c47aca5d3571f7673a5e9cc";
            sha256 = "b0f73c2f50df5f24e78fae6d04f1e95131c65ea3ea13fd8998a317a5d632a51f";
          };
          glslang = pkgs.fetchurl {
            url = "https://codeload.github.com/KhronosGroup/glslang/tar.gz/e1b562a8bed273a02f30b59b66a5d499793cede5";
            sha256 = "907174a24713c6202c146f164bf81783f1fbc79c8cb821a30f18f159eb980312";
          };
          spirvTools = pkgs.fetchurl {
            url = "https://codeload.github.com/KhronosGroup/SPIRV-Tools/tar.gz/ef96ed763b43b59b33b31b362f09a02b729fa1c9";
            sha256 = "82c62146083fd558735a3171cf97cfc47903ca7d368482e87f94bd44883c0f00";
          };
          spirvHeaders = pkgs.fetchurl {
            url = "https://codeload.github.com/KhronosGroup/SPIRV-Headers/tar.gz/04fd3caa1e8267e4d95c806cad901181728e1006";
            sha256 = "392f4801409aad9c4f1b77745f179952fd6264e4c8bd0fc1bc45dfa6807bf6d0";
          };
        in
        ''
          mkdir -p "$out/third_party/glslang" "$out/third_party/spirv-tools" "$out/third_party/spirv-headers"
          tar -xzf ${shaderc} --strip-components=1 -C "$out"
          tar -xzf ${glslang} --strip-components=1 -C "$out/third_party/glslang"
          tar -xzf ${spirvTools} --strip-components=1 -C "$out/third_party/spirv-tools"
          tar -xzf ${spirvHeaders} --strip-components=1 -C "$out/third_party/spirv-headers"
        ''
      );

      llamaCpp = (pkgs.llama-cpp.override { vulkanSupport = true; }).overrideAttrs (
        _: prev: {
          version = "1.1.1-unstable-2026-12-18";
          src = pkgs.fetchFromGitHub {
            owner = "ggml-org";
            repo = "llama.cpp";
            rev = "3ea58b123c87a5a9f414fd9cd7476092655e6b8f";
            hash = "sha256-j1GNe1kjM017pT7PxVFKNZQTTnIZCAkrl78n6GM7IC8=";
          };
          npmDepsHash = "sha256-DTRhawes52okfj8z8F5fhrU7KeAOUoxyAcb1xaaRyiw=";
          nativeBuildInputs = (prev.nativeBuildInputs or [ ]) ++ singleton pkgs.python3;
          cmakeFlags =
            (prev.cmakeFlags or [ ]) ++ singleton "-DGGML_VULKAN_SHADERC_SOURCE_DIR=${llamaVkShadercSrc}";
          doCheck = false;
        }
      );
      llamaServer = getExe' llamaCpp "llama-server";
    in
    {
      options.inference = {
        port = mkOption {
          type = types.port;
          default = 8091;
          description = ''
            llama-swap's OpenAI-compatible endpoint. Not 8080, which SABnzbd
            holds.
          '';
        };

        extraAllowedSubnets = mkOption {
          type = types.listOf types.str;
          default = [ ];
          description = "extra subnets permitted to reach llama-swap";
        };

        models = mkOption {
          default = { };
          description = ''
            The served catalog: attr name = the model id clients request
            (e.g. `local/qwen3.8-27b-q6-k` from opencode would name this
            "qwen3.8-27b-q6-k"). Each entry becomes a llama-swap model with a
            generated llama-server cmd. Adding a model = drop the GGUF in
            /var/lib/models, add an entry, switch.
          '';
          type = types.attrsOf (
            types.submodule {
              options = {
                file = mkOption {
                  type = types.str;
                  description = "GGUF filename relative to /var/lib/models (or an absolute path)";
                };
                mmproj = mkOption {
                  type = types.nullOr types.str;
                  default = null;
                  description = "optional multimodal projector GGUF path relative to /var/lib/models (or absolute)";
                };
                vision = mkOption {
                  type = types.bool;
                  default = false;
                  description = "whether clients should advertise image input support for this model";
                };
                fullOffload = mkOption {
                  type = types.bool;
                  default = true;
                  description = "pass `-ngl 999`; set false for hybrid GPU+RAM models using `--fit on`";
                };
                context = mkOption {
                  type = types.ints.positive;
                  default = 262144;
                  description = "total context window served by llama-server";
                };
                output = mkOption {
                  type = types.ints.positive;
                  default = 16384;
                  description = "maximum output OpenCode should reserve per response";
                };
                flags = mkOption {
                  type = types.listOf types.str;
                  default = [ ];
                  example = [
                    "--flash-attn"
                    "on"
                  ];
                  description = "extra llama-server flags";
                };
                ttl = mkOption {
                  type = types.int;
                  default = 600;
                  description = "seconds idle before llama-swap unloads the model";
                };
                aliases = mkOption {
                  type = types.listOf types.str;
                  default = [ ];
                  description = "extra model ids that resolve to this entry";
                };
                efforts = mkOption {
                  type = types.attrsOf types.str;
                  default = { };
                  example = {
                    high = "xhigh";
                  };
                  description = ''
                    omp's thinking levels renamed to those the model's chat
                    template accepts; a level left out is sent as named.
                  '';
                };
              };
            }
          );
        };

        openCodeModels = mkOption {
          type = types.attrsOf types.anything;
          readOnly = true;
          description = "OpenCode metadata for every served model id and alias";
        };

        ompModels = mkOption {
          type = types.listOf types.anything;
          readOnly = true;
          description = "omp models.yml entries for every served model id and alias";
        };
      };

      config = {
        inference.openCodeModels =
          cfg.models
          |> mapAttrsToList (
            name: m:
            (singleton name ++ m.aliases)
            |> lib.lists.map (
              id:
              nameValuePair id {
                name = id;
                tool_call = true;
                modalities = {
                  input =
                    if m.vision then
                      [
                        "text"
                        "image"
                      ]
                    else
                      singleton "text";
                  output = singleton "text";
                };
                limit = {
                  inherit (m) context output;
                };
              }
            )
          )
          |> concatLists
          |> listToAttrs;

        inference.ompModels =
          cfg.models
          |> mapAttrsToList (
            name: m:
            (singleton name ++ m.aliases)
            |> lib.lists.map (id: {
              inherit id;
              name = id;
              reasoning = true;
              input =
                if m.vision then
                  [
                    "text"
                    "image"
                  ]
                else
                  singleton "text";
              contextWindow = m.context;
              maxTokens = m.output;
              compat.reasoningEffortMap = m.efforts;
            })
          )
          |> concatLists;

        services.llama-swap = {
          enable = true;
          # The firewall handles reachability.
          listenAddress = "0.0.0.0";
          inherit (cfg) port;
          openFirewall = false;

          settings = {
            # A cold model can take longer to load than the 120s default
            # health check allows.
            healthCheckTimeout = 600;

            models =
              cfg.models
              |> mapAttrs (
                _: m: {
                  # ${PORT} is llama-swap's macro, escaped so Nix passes it
                  # through verbatim.
                  cmd =
                    [
                      llamaServer
                      "--port \${PORT}"
                      "--host 127.0.0.1" # children speak only to the proxy
                      "-m ${if lib.strings.hasPrefix "/" m.file then m.file else "${modelsDir}/${m.file}"}"
                    ]
                    ++ optionals (m.mmproj != null) (
                      singleton "--mmproj ${
                        if lib.strings.hasPrefix "/" m.mmproj then m.mmproj else "${modelsDir}/${m.mmproj}"
                      }"
                    )
                    ++ optionals m.fullOffload (singleton "-ngl 999")
                    ++ [
                      "-c ${toString m.context}"
                      "--no-webui"
                    ]
                    ++ m.flags
                    |> concatStringsSep " ";
                  inherit (m) ttl aliases;
                }
              );
          };
        };

        systemd.services.llama-swap.serviceConfig = {
          # Upstream leaves PrivateDevices false but grants no device class;
          # this opens the DRM render path Vulkan needs.
          SupplementaryGroups = [
            "render"
            "video"
          ];
          DevicePolicy = "closed";
          DeviceAllow = singleton "char-drm rw";

          # Child servers use loopback; clients use the tailnet plus any
          # role-specific private subnet. No public internet.
          IPAddressAllow = fences.loopback ++ singleton fences.tailnet ++ cfg.extraAllowedSubnets;
          IPAddressDeny = "any";
        };

        # World-readable so the DynamicUser service can read the models;
        # group write is scoped to `models`, not all of `users`.
        users.groups.models = { };
        systemd.tmpfiles.rules = singleton "d ${modelsDir} 0775 ${config.primaryUser} models -";

        # `hf download` fetches GGUFs into the models directory; hf_xet makes
        # it pull chunks in parallel.
        environment.systemPackages = [
          llamaCpp
          (pkgs.python3.withPackages (
            ps: singleton ps.huggingface-hub ++ ps.huggingface-hub.optional-dependencies.hf_xet
          ))
        ];
      };
    };

  flake.nixosModules.inference-radeon-24gb =
    { lib, ... }:
    let
      # qwen3.8 is hybrid SSM/attention (full attention every 4th layer), so
      # even long contexts fit a 24G card; q8 KV halves what remains, so Q4
      # takes 144K. Unsloth's UD-Q4_K_XL measured a hair better than plain Q4_K_M
      # at the same size and speed.
      qwen38 = context: file: qwen38With { inherit context file; };
      # Fine-tunes trained with the MTP head off ship it empty, so they run
      # without the draft; one slot keeps the whole context for one request.
      qwen38NoMtp =
        context: file:
        qwen38With {
          inherit context file;
          mtp = false;
        };
      qwen38With =
        {
          context,
          file,
          mtp ? true,
        }:
        {
          inherit context file;
          output = 8192;
          # The template takes low, medium and xhigh and raises on any other
          # level, which omp's minimal and high would send.
          efforts = {
            minimal = "low";
            high = "xhigh";
          };
          flags =
            baseFlags
            ++ [
              # The GGUFs' own template raises on any system message after the
              # first, which OpenCode sends; this copy renders it as a system
              # turn instead. Drop it once the upstream template accepts them.
              "--chat-template-file"
              "${./qwen38.jinja}"
              "--cache-type-k"
              "q8_0"
              "--cache-type-v"
              "q8_0"
            ]
            ++ (
              if mtp then
                mtpFlags
              else
                [
                  "-np"
                  "1"
                ]
            );
        };
    in
    {
      imports = lib.lists.singleton self.nixosModules.inference;

      inference.models = {
        "qwen3.8-27b-ud-q4-k-xl" = qwen38 147456 "Qwen3.8-27B-UD-Q4_K_XL.gguf";
        # orcarouter's uncensored fine-tune, pulled from Ollama's registry
        # (registry.ollama.ai/v2/orcarouter/qwen3.8-27b-uncensored/blobs/…),
        # which serves the same GGUF without Hugging Face's sign-in gate.
        "qwen3.8-27b-uncensored-q4-k-m" = qwen38 147456 "Qwen3.8-27B-Uncensored-Q4_K_M.gguf";
        # Nous Research's Arete-27B (Qwen3.8-27B post-trained against
        # CCP-aligned answers), bartowski's Q4_K_M of the Apache-2.0 weights.
        # Its template is Qwen3.8's own; it was trained without the MTP head.
        "arete-27b-q4-k-m" = qwen38NoMtp 147456 "NousResearch_Arete-27B-Q4_K_M.gguf";
      };
    };

  # The OpenCode client view of this host's catalog.
  flake.homeModules.inference-client =
    { lib, osConfig, ... }:
    let
      inherit (lib.ship) opencode;
    in
    {
      home.sessionVariables = opencode.environment;

      home.file.".config/opencode/opencode.jsonc" = {
        force = true;
        text = lib.strings.toJSON (
          opencode.config {
            name = "${osConfig.networking.hostName} local inference";
            baseURL = "http://127.0.0.1:${toString osConfig.inference.port}/v1";
            models = osConfig.inference.openCodeModels;
            keyFile = osConfig.secrets.opencode-key.path;
          }
        );
      };
    };
}
