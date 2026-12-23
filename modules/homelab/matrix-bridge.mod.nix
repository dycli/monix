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
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe getExe';
      inherit (lib.options) mkOption;
      inherit (lib.strings) concatStringsSep escapeShellArg;
      inherit (lib) types;
      inherit (lib.ship) fences topology;

      cfg = config.matrixBridge;
      ownerUser = topology.seat.user;
      ownerGroup = config.users.users.${ownerUser}.group;
      configPath = "/var/lib/matrix-bridge/config.json";
      matrixBridge = lib.ship.rustTool pkgs { src = ./matrix-bridge; };
      mxCli = pkgs.writeShellApplication {
        name = "mx";
        text = ''
          exec ${getExe matrixBridge} --config ${escapeShellArg configPath} "$@"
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
            "endgrain"
            "comms"
          ];
          description = "Initial logical channels created as unencrypted private rooms on bootstrap.";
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
              ExecStart = "${getExe matrixBridge} --config ${escapeShellArg configPath} serve --with-sync";
              Restart = "on-failure";
              RestartSec = 5;
              SocketBindDeny = "any";
              SocketBindAllow = singleton "tcp:${toString cfg.port}";
              # Talks only to local tuwunel (127.0.0.1:6167) and listens on loopback.
              IPAddressAllow = fences.loopback;
              IPAddressDeny = "any";
            };
        };
      };
    };
}
