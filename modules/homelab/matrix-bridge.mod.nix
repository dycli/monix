# Modular Matrix connector (./matrix-bridge) talking to Water's local tuwunel
# homeserver on loopback:
#   - matrix-bridge-bootstrap.service registers the bot once via the existing
#     TUWUNEL_REGISTRATION_TOKEN, creates initial unencrypted private rooms,
#     invites the owner, and saves /var/lib/matrix-bridge/config.json (0600).
#   - matrix-bridge.service runs the Bearer-authenticated HTTP gateway
#     (/health, /send, /messages, /hooks/endgrain) alongside a /sync loop.
#   - `mx` on PATH wraps the binary with the managed config for scripts/alerts.
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.matrix-bridge;
  flake.nixosModules.matrix-bridge =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) optionalAttrs;
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe getExe';
      inherit (lib.options) mkOption;
      inherit (lib.strings) concatStringsSep escapeShellArg toJSON;
      inherit (lib) types;
      inherit (lib.ship) fences topology;

      cfg = config.matrixBridge;
      ownerUser = topology.seat.user;
      ownerGroup = config.users.users.${ownerUser}.group;
      ownerHome = config.users.users.${ownerUser}.home;
      ternDir = "${ownerHome}/.config/tern";
      ternSocket = "${ternDir}/daemon.sock";
      configPath = "/var/lib/matrix-bridge/config.json";
      hasTernRoutes = cfg.ternRoutes != { };
      routesFile = pkgs.writeText "matrix-bridge-tern-routes.json" (toJSON cfg.ternRoutes);
      matrixBridge = lib.ship.rustTool pkgs { src = ./matrix-bridge; };
      mxCli = pkgs.writeShellApplication {
        name = "mx";
        text = ''
          exec ${getExe matrixBridge} --config ${escapeShellArg configPath} "$@"
        '';
      };
      inboundHook = pkgs.writeShellApplication {
        name = "matrix-bridge-inbound";
        runtimeInputs = [
          pkgs.coreutils
          pkgs.curl
          pkgs.jq
        ];
        text = ''
          set -euo pipefail
          channel="''${MX_CHANNEL:-}"
          [ -n "$channel" ] || exit 0

          # Direct HTTP webhook for the household grocery optimizer (#grocery).
          if [ "$channel" = "grocery" ]; then
            payload=$(jq -n --arg sender "''${MX_SENDER:-matrix}" --arg body "''${MX_BODY:-}" '{sender:$sender, body:$body}')
            reply=$(curl -sS --max-time 45 -X POST \
              -H 'Content-Type: application/json' \
              -d "$payload" \
              http://127.0.0.1:8975/api/inbound | jq -r '.reply // .error // empty' 2>/dev/null || true)
            if [ -n "''${MX_ROOM_ID:-}" ] && [ -n "''${MX_EVENT_ID:-}" ]; then
              ${getExe matrixBridge} --config ${escapeShellArg configPath} react "$MX_ROOM_ID" "$MX_EVENT_ID" "🛒" >/dev/null 2>&1 || true
            fi
            if [ -n "$reply" ]; then
              ${getExe matrixBridge} --config ${escapeShellArg configPath} send -c grocery "$reply" >/dev/null 2>&1 || true
            fi
            exit 0
          fi

          tab=$(jq -r --arg ch "$channel" '.[$ch] // empty' ${routesFile})
          [ -n "$tab" ] || exit 0

          export HOME=${escapeShellArg ownerHome}
          export TERN_DAEMON_SOCKET=${escapeShellArg ternSocket}
          tern_bin="/run/current-system/sw/bin/tern"

          if [ ! -x "$tern_bin" ] || [ ! -S "$TERN_DAEMON_SOCKET" ]; then
            printf "Tern daemon isn't reachable on Water right now.\n"
            exit 0
          fi

          block_id=$("$tern_bin" inspect --json | jq -r --arg tab "$tab" '
            [.sessions[]?.tabs[]? | select(.name == $tab) | .blocks[]? | select(.live == true) | .id][0] // empty
          ')
          if [ -z "$block_id" ]; then
            printf "Tern tab '%s' isn't currently running.\n" "$tab"
            exit 0
          fi

          prompt=$(printf '[Matrix | %s | from %s]\n%s\n\n(Reply to Dylan in Matrix via: mx send -c %s "..." as well as in this thread.)' \
            "$channel" "''${MX_SENDER:-unknown}" "''${MX_BODY:-}" "$channel")

          "$tern_bin" send "$block_id" paste "$prompt"
          sleep 0.3
          "$tern_bin" send "$block_id" keys Return

          if [ -n "''${MX_ROOM_ID:-}" ] && [ -n "''${MX_EVENT_ID:-}" ]; then
            ${getExe matrixBridge} --config ${escapeShellArg configPath} react "$MX_ROOM_ID" "$MX_EVENT_ID" "👀" >/dev/null 2>&1 || true
          fi
        '';
      };
    in
    {
      options.matrixBridge = {
        port = mkOption {
          type = types.port;
          default = 8998;
          readOnly = true;
          description = "Loopback port of the Bearer-authenticated Matrix HTTP gateway.";
        };
        botUser = mkOption {
          type = types.str;
          default = "water";
          description = "Localpart of the Matrix bot account registered on tuwunel.";
        };
        displayName = mkOption {
          type = types.str;
          default = "Water";
          description = "Matrix profile display name for the bot account.";
        };
        owner = mkOption {
          type = types.str;
          default = "@dylan:chat.su.is";
          description = "Owner MXID invited to created rooms and allowed to issue invites/commands.";
        };
        channels = mkOption {
          type = types.listOf types.str;
          default = [
            "alerts"
            "bob"
            "endgrain"
            "comms"
          ];
          description = "Initial logical channels created as unencrypted private rooms on bootstrap.";
        };
        ternRoutes = mkOption {
          type = types.attrsOf types.str;
          default = {
            bob = "bob";
          };
          description = "Map of Matrix channel alias -> Tern tab name for live two-way replies.";
        };
      };

      config = {
        environment.systemPackages = singleton mxCli;

        systemd.services.matrix-bridge-bootstrap = {
          description = "Register Matrix bot on local tuwunel and create initial rooms";
          wantedBy = singleton "multi-user.target";
          after = singleton "tuwunel.service";
          wants = singleton "tuwunel.service";
          before = singleton "matrix-bridge.service";
          serviceConfig = {
            Type = "oneshot";
            RemainAfterExit = true;
            EnvironmentFile = config.matrix.registrationTokenEnvFile;
          };
          script = ''
            set -euo pipefail
            ${getExe' pkgs.coreutils "install"} -d -m 0700 -o ${escapeShellArg ownerUser} -g ${escapeShellArg ownerGroup} /var/lib/matrix-bridge

            if [ ! -s ${escapeShellArg configPath} ]; then
              ${getExe matrixBridge} --config ${escapeShellArg configPath} init \
                --homeserver http://127.0.0.1:${toString config.matrix.port} \
                --username ${escapeShellArg cfg.botUser} \
                --display-name ${escapeShellArg cfg.displayName} \
                --invite ${escapeShellArg cfg.owner} \
                --channels ${escapeShellArg (concatStringsSep "," cfg.channels)} \
                --room-prefix ${escapeShellArg "${cfg.displayName} · "} \
                --gateway-listen 127.0.0.1:${toString cfg.port}
              ${getExe' pkgs.coreutils "chown"} -R ${escapeShellArg ownerUser}:${escapeShellArg ownerGroup} /var/lib/matrix-bridge
              ${getExe' pkgs.coreutils "chmod"} 0700 /var/lib/matrix-bridge
              ${getExe' pkgs.coreutils "chmod"} 0600 ${escapeShellArg configPath}
            fi
          '';
        };

        systemd.services.matrix-bridge = {
          description = "Matrix alert, webhook, and two-way comms bridge";
          wantedBy = singleton "multi-user.target";
          after = [
            "tuwunel.service"
            "matrix-bridge-bootstrap.service"
          ];
          wants = [
            "tuwunel.service"
            "matrix-bridge-bootstrap.service"
          ];
          serviceConfig =
            lib.attrsets.removeAttrs lib.ship.hardened.tenant [
              "PrivateUsers"
            ]
            // {
              User = ownerUser;
              Group = ownerGroup;
              StateDirectory = "matrix-bridge";
              StateDirectoryMode = "0700";
              ExecStart =
                if hasTernRoutes then
                  "${getExe matrixBridge} --config ${escapeShellArg configPath} serve --with-sync --exec ${getExe inboundHook}"
                else
                  "${getExe matrixBridge} --config ${escapeShellArg configPath} serve --with-sync";
              Restart = "on-failure";
              RestartSec = 5;
              SocketBindDeny = "any";
              SocketBindAllow = singleton "tcp:${toString cfg.port}";
              # Talks only to local tuwunel (127.0.0.1:6167) and listens on loopback.
              IPAddressAllow = fences.loopback;
              IPAddressDeny = "any";
            }
            // optionalAttrs hasTernRoutes {
              RestrictAddressFamilies = [
                "AF_UNIX"
                "AF_INET"
                "AF_INET6"
              ];
              # Expose only bridge's Tern socket dir under /home; keep the rest of /home hidden.
              ProtectHome = "tmpfs";
              BindPaths = singleton ternDir;
            };
        };
      };
    };
}
