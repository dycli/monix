# Socket-activated household image generation service (`yeoman-image@`),
# running Codex under its own account so no assistant holds its credentials.
{ inputs, ... }:
{
  flake.nixosModules.libri =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe;

      common = import ./common.nix {
        inherit
          config
          inputs
          lib
          pkgs
          ;
      };
      inherit (common) fence;

      draw = pkgs.writeShellApplication {
        name = "yeoman-image";
        runtimeInputs = [
          pkgs.codex
          pkgs.jq
          pkgs.coreutils
        ];
        text = ''
          description=$(head -c 4000)
          model=gpt-6-luna
          cd "$(mktemp -d)"
          out=$(timeout 300 codex exec --skip-git-repo-check --ephemeral \
            --ignore-user-config --ignore-rules -s read-only \
            -m "$model" -c model_reasoning_effort=low --json \
            "Make exactly one picture with your image tool from the description below, then answer only: done.

          $description" < /dev/null)
          # One journal line per picture, where `usage` counts the
          # household's share of the subscription.
          jq -rR --arg m "$model" 'fromjson? | select(.type == "turn.completed") | .usage
            | "yeoman-image: tokens model=\($m) input=\(.input_tokens - .cached_input_tokens) cache_read=\(.cached_input_tokens) cache_write=0 output=\(.output_tokens)"' <<< "$out" >&2
          id=$(jq -rR 'fromjson? | select(.type == "thread.started") | .thread_id' <<< "$out" | head -1)
          [ -n "$id" ] || exit 1
          dir="$CODEX_HOME/generated_images/$id"
          trap 'rm -rf "$dir"' EXIT
          for f in "$dir"/*.png; do
            cat "$f"
            exit 0
          done
          exit 1
        '';
      };
    in
    {
      users.users.yeoman-image = {
        isSystemUser = true;
        group = "yeoman-image";
        home = "/var/lib/yeoman-image";
      };
      users.groups.yeoman-image = { };

      systemd.sockets.yeoman-image = {
        description = "Pictures for the household assistants";
        wantedBy = singleton "sockets.target";
        socketConfig = {
          ListenStream = "/run/yeoman-image.sock";
          Accept = true;
          MaxConnections = 2;
          SocketMode = "0660";
          SocketGroup = "yeoman-image";
        };
      };

      systemd.services."yeoman-image@" = {
        description = "One picture for a household assistant";
        environment = {
          HOME = "/var/lib/yeoman-image";
          CODEX_HOME = "/var/lib/yeoman-image";
        };
        serviceConfig =
          lib.ship.hardened.tenant
          // fence
          // {
            User = "yeoman-image";
            Group = "yeoman-image";
            StateDirectory = "yeoman-image";
            StateDirectoryMode = "0700";
            ExecStart = getExe draw;
            StandardInput = "socket";
            StandardOutput = "socket";
            StandardError = "journal";
            BindReadOnlyPaths = singleton "${pkgs.emptyDirectory}:/etc/codex";
          };
      };
    };
}
