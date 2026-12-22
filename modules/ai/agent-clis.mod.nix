# The agent CLIs come from numtide's llm-agents, which tracks upstream daily,
# so the CLIs, the harnesses Libri runs and the desktop apps
# (agent-desktops.mod.nix) move together on one `nix flake update llm-agents`.
{ self, inputs, ... }:
{
  flake.commonModules.default = self.commonModules.agent-clis;
  flake.commonModules.agent-clis =
    { lib, ... }:
    {
      nixpkgs.overlays = lib.lists.singleton (
        final: _:
        let
          inherit (lib.lists) optionals singleton;
          inherit (lib.meta) getExe;
          system = final.stdenv.hostPlatform.system;
          agents = inputs.llm-agents.packages.${system};

          vibeHarnessWheels = {
            x86_64-linux = {
              url = "https://files.pythonhosted.org/packages/17/c8/3b329b2eb1b6ae0eaeea658917c0a9740409cfc86ea427a35bac66bcd7db/mistralai_vibe_harness-0.1.44-cp312-abi3-manylinux_2_28_x86_64.whl";
              sha256 = "8c2470717db25efa16c724ed519cb372fdde346b8425643683e5aa38248b7801";
            };
            aarch64-linux = {
              url = "https://files.pythonhosted.org/packages/ec/82/f0c7ce0b20ad17bac7ae36b4f2f6939c14e5d5afae502d9a70bf7988612b/mistralai_vibe_harness-0.1.44-cp312-abi3-manylinux_2_28_aarch64.whl";
              sha256 = "65977d70771a44e32a13cd2129674f1bf70651e0200da57525d4977c679aac9b";
            };
            aarch64-darwin = {
              url = "https://files.pythonhosted.org/packages/7f/0b/c145bffed109feae38dba1f395f2a535266103fa603035b3a41e197b3503/mistralai_vibe_harness-0.1.44-cp312-abi3-macosx_11_0_arm64.whl";
              sha256 = "6cb9ca45c42e07924fdb99dfc6622a50dc7108621c8db2912b787806bbb4e897";
            };
            x86_64-darwin = {
              url = "https://files.pythonhosted.org/packages/77/e3/73a7b95780c4b92b5c7b58ea02ade2a19317f7d7e6561055cb503dc56d04/mistralai_vibe_harness-0.1.44-cp312-abi3-macosx_10_12_x86_64.whl";
              sha256 = "08910252420e78537e7e358d8592759bf133d920df9df05f4665f3727d7b19ef";
            };
          };

          # Drop this wrapper once upstream llm-agents bundles
          # mistralai-vibe-harness and exports PYTHONPATH for the worker.
          mistralai-vibe-harness = final.python3.pkgs.buildPythonPackage {
            pname = "mistralai-vibe-harness";
            version = "0.1.44";
            format = "wheel";
            src = final.fetchurl vibeHarnessWheels.${system};
            nativeBuildInputs = optionals final.stdenv.hostPlatform.isLinux (singleton final.autoPatchelfHook);
            buildInputs = optionals final.stdenv.hostPlatform.isLinux (singleton final.stdenv.cc.cc.lib);
            dependencies = [
              final.python3.pkgs.structlog
              final.python3.pkgs.tenacity
            ];
            pythonRelaxDeps = true;
            dontCheckRuntimeDeps = true;
          };

          # vibe-acp spawns a child `sys.executable -P -c ...` worker that
          # reads PYTHONPATH rather than inheriting the parent's site.addsitedir.
          mistral-vibe = final.symlinkJoin {
            name = "mistral-vibe-${agents.mistral-vibe.version}";
            paths = singleton agents.mistral-vibe;
            nativeBuildInputs = [
              final.makeWrapper
              final.python3.pkgs.wrapPython
            ];
            postBuild = ''
              buildPythonPath "${agents.mistral-vibe} ${mistralai-vibe-harness} ${final.python3.pkgs.structlog} ${final.python3.pkgs.tenacity}"
              for bin in vibe vibe-acp vibe-app-server; do
                rm "$out/bin/$bin"
                makeWrapper "${agents.mistral-vibe}/bin/$bin" "$out/bin/$bin" \
                  --prefix PYTHONPATH : "$program_PYTHONPATH"
              done
            '';
            inherit (agents.mistral-vibe) meta;
          };

          # Bridge Tern's `_session/steering` to `agy acp`'s concurrent
          # `session/prompt` so mid-turn steering works everywhere without
          # sending `session/cancel`, and default ACP / bare interactive runs
          # to `--dangerously-skip-permissions` so resumed Tern panes keep
          # allow-all (opt out with `--sandbox` or `AGY_NO_SKIP_PERMISSIONS=1`).
          agyWrapper = final.writeShellScript "agy" ''
            if [ "''${1:-}" = "acp" ]; then
              skip_perm=1
              if [ "''${AGY_NO_SKIP_PERMISSIONS:-}" = "1" ]; then
                skip_perm=0
              else
                for arg in "$@"; do
                  case "$arg" in
                    --dangerously-skip-permissions|--sandbox|--login|--help|-h|--version|-v)
                      skip_perm=0
                      break
                      ;;
                  esac
                done
              fi
              if [ "$skip_perm" = "1" ]; then
                exec ${getExe final.python3} -u ${./agy-acp-steer.py} ${agents.antigravity-cli}/bin/agy "$@" --dangerously-skip-permissions
              fi
              exec ${getExe final.python3} -u ${./agy-acp-steer.py} ${agents.antigravity-cli}/bin/agy "$@"
            fi
            if [ "$#" -eq 0 ] && [ "''${AGY_NO_SKIP_PERMISSIONS:-}" != "1" ]; then
              exec ${agents.antigravity-cli}/bin/agy --dangerously-skip-permissions
            fi
            exec ${agents.antigravity-cli}/bin/agy "$@"
          '';

          antigravity-cli = final.symlinkJoin {
            name = "antigravity-cli-${agents.antigravity-cli.version}";
            paths = singleton agents.antigravity-cli;
            postBuild = ''
              rm "$out/bin/agy"
              ln -s ${agyWrapper} "$out/bin/agy"
            '';
            inherit (agents.antigravity-cli) meta;
          };
        in
        {
          inherit (agents)
            claude-code
            codex
            dsh
            grok
            muse-code
            omp
            pi
            ;
          inherit antigravity-cli mistral-vibe;
          # llm-agents keeps OpenCode 1.x as `opencode`; 2.x is `opencode2`.
          opencode = agents.opencode2;
        }
      );
    };
}
