# Personal distraction-free Socratic learning studio at https://learn.<domain>
# (tailnet only): structured tracks/courses/items & interactive stage in SQLite
# (/var/lib/learn), sandboxed local code execution (OpenJDK 21, Python, Bash),
# standalone subscription Tutor daemon (`learn-tutor`, Claude Max / Google AI
# Ultra, zero Libri dependency), optional Hex local voice STT, and a loopback
# MCP door (`mcpPort`) for Tutor agency.
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.learn;
  flake.nixosModules.learn =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) optionalAttrs removeAttrs;
      inherit (lib.lists) optionals singleton;
      inherit (lib.meta) getExe;
      inherit (lib.modules) mkForce;
      inherit (lib.options) mkOption;
      inherit (lib) types;
      inherit (lib.ship) fences topology;

      cfg = config.learn;
      port = 8994;
      tutorGroup = "learn-tutor";
      tutorSocket = "/run/learn-tutor/tutor.sock";
      hexSpeechEnabled = config.services ? hexSpeechProxy && config.services.hexSpeechProxy.enable;
      learn = lib.ship.rustTool pkgs { src = ./learn; };
    in
    {
      options.learn = {
        mcpPort = mkOption {
          type = types.port;
          default = 8995;
          readOnly = true;
          description = "Loopback port of the assistants' MCP door, at /mcp.";
        };
      };

      config = {
        shipProxy.routes.learn = {
          inherit port;
          proxyExtra = ''
            proxy_buffering off;
            proxy_read_timeout 3600s;
          '';
        };

        users.users.learn = {
          isSystemUser = true;
          group = "learn";
        };
        users.groups.learn.members = singleton topology.seat.user;
        users.groups.${tutorGroup} = { };

        systemd.services.learn-tutor = {
          description = "Standalone subscription-backed Socratic Tutor daemon for learn.su.is";
          wantedBy = singleton "multi-user.target";
          after = [
            "network-online.target"
            "learn.service"
          ];
          wants = [
            "network-online.target"
            "learn.service"
          ];
          environment = {
            HOME = topology.seat.home;
            USER = topology.seat.user;
            XDG_CONFIG_HOME = "${topology.seat.home}/.config";
            XDG_DATA_HOME = "${topology.seat.home}/.local/share";
            PATH = mkForce "/etc/profiles/per-user/${topology.seat.user}/bin:/run/current-system/sw/bin:${pkgs.coreutils}/bin:${pkgs.util-linux}/bin";
            LEARN_TUTOR_SOCKET = tutorSocket;
            LEARN_TUTOR_STATE = "%S/learn-tutor";
            LEARN_TUTOR_WORKDIR = topology.seat.home;
            LEARN_MCP_URL = "http://127.0.0.1:${toString cfg.mcpPort}/mcp";
          };
          serviceConfig = {
            User = topology.seat.user;
            Group = tutorGroup;
            SupplementaryGroups = singleton "users";
            WorkingDirectory = topology.seat.home;
            RuntimeDirectory = "learn-tutor";
            RuntimeDirectoryMode = "0750";
            StateDirectory = "learn-tutor";
            StateDirectoryMode = "0750";
            UMask = "0007";
            ExecStart = "${getExe learn} tutor";
            Restart = "on-failure";
            RestartSec = 3;
            LimitCORE = 0;
          };
        };

        systemd.services.learn = {
          description = "Personal learning studio and sandboxed code runner";
          wantedBy = singleton "multi-user.target";
          after = [
            "network-online.target"
          ]
          ++ optionals hexSpeechEnabled (singleton "hex-speech-proxy.service");
          wants = singleton "network-online.target";
          path = [
            pkgs.jdk21_headless
            pkgs.python3
            pkgs.bash
            pkgs.coreutils
          ];
          environment = {
            LEARN_LISTEN = "127.0.0.1:${toString port}";
            LEARN_MCP_LISTEN = "127.0.0.1:${toString cfg.mcpPort}";
            LEARN_STATE = "%S/learn";
            LEARN_TUTOR_SOCKET = tutorSocket;
          }
          // optionalAttrs hexSpeechEnabled {
            LEARN_HEX_SPEECH_SOCKET = config.services.hexSpeechProxy.socketPath;
          };
          serviceConfig =
            removeAttrs lib.ship.hardened.tenant [
              "PrivateUsers"
              "UMask"
            ]
            // {
              User = "learn";
              Group = "learn";
              SupplementaryGroups =
                singleton tutorGroup ++ optionals hexSpeechEnabled (singleton config.services.hexSpeechProxy.group);
              StateDirectory = "learn";
              StateDirectoryMode = "0750";
              UMask = "0027";
              ExecStart = getExe learn;
              Restart = "on-failure";
              RestrictAddressFamilies = [
                "AF_UNIX"
                "AF_INET"
                "AF_INET6"
              ];
              SocketBindDeny = "any";
              SocketBindAllow = [
                "tcp:${toString port}"
                "tcp:${toString cfg.mcpPort}"
              ];
              # Loopback only (nginx + MCP); compiled student code has zero egress.
              IPAddressAllow = fences.loopback;
              IPAddressDeny = "any";
            };
        };
      };
    };
}
