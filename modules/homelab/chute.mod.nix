# Cross-device shared clipboard and file drop daemon (`chute serve`),
# Wayland clipboard watcher (`chute watch`), and CLI (`chute`).
{ self, inputs, ... }:
{
  flake.nixosModules.lab = self.nixosModules.chute;
  flake.nixosModules.chute =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) optionalAttrs;
      inherit (lib.lists) optional singleton;
      inherit (lib.meta) getExe;
      inherit (lib.modules) mkIf;
      inherit (lib.options) mkEnableOption mkOption;
      inherit (lib) types;
      inherit (lib.ship) fences;
      inherit (lib.ship.topology) seat;

      cfg = config.services.chute;
    in
    {
      options.services.chute = {
        enable = mkEnableOption "Chute cross-device shared clipboard and file drop service";

        package = mkOption {
          type = types.package;
          default = inputs.chute.packages.${pkgs.stdenv.hostPlatform.system}.default;
          description = "Chute package providing serve, watch, CLI, and mcp subcommands.";
        };

        port = mkOption {
          type = types.port;
          default = 8986;
          description = "Loopback TCP port for the Chute HTTP and SSE server.";
        };

        subdomain = mkOption {
          type = types.str;
          default = "chute";
          description = "Subdomain registered with shipProxy.";
        };

        tokenFile = mkOption {
          type = types.str;
          description = "Host path to the Bearer token file readable by the chute group.";
        };

        apkPath = mkOption {
          type = types.nullOr types.str;
          default = "/var/lib/chute/chute.apk";
          description = "Optional path to the Android APK served at /chute.apk when present.";
        };

        watchUser = mkOption {
          type = types.nullOr types.str;
          default = null;
          description = "Desktop user running the chute-watch Wayland clipboard sync user service.";
        };
      };

      config = {
        users.users.chute = mkIf cfg.enable {
          isSystemUser = true;
          group = "chute";
        };

        users.groups.chute = mkIf cfg.enable {
          members = singleton seat.user ++ optional (cfg.watchUser != null) cfg.watchUser;
        };

        environment.systemPackages = mkIf cfg.enable (singleton cfg.package);

        shipProxy.routes.${cfg.subdomain} = mkIf cfg.enable {
          inherit (cfg) port;
          proxyExtra = ''
            client_max_body_size 260m;
            proxy_buffering off;
            proxy_request_buffering off;
            proxy_read_timeout 3600s;
          '';
        };

        systemd.services.chute = mkIf cfg.enable {
          description = "Chute cross-device shared clipboard and file drop server";
          wantedBy = singleton "multi-user.target";
          after = singleton "network-online.target";
          wants = singleton "network-online.target";
          environment = {
            CHUTE_LISTEN = "127.0.0.1:${toString cfg.port}";
            CHUTE_DATA_DIR = "/var/lib/chute";
            CHUTE_TOKEN_FILE = cfg.tokenFile;
          }
          // optionalAttrs (cfg.apkPath != null) {
            CHUTE_APK_PATH = cfg.apkPath;
          };
          serviceConfig = lib.ship.hardened.tenant // {
            User = "chute";
            Group = "chute";
            StateDirectory = "chute";
            StateDirectoryMode = "0750";
            UMask = "0027";
            ReadOnlyPaths = singleton cfg.tokenFile;
            ExecStart = "${getExe cfg.package} serve";
            Restart = "on-failure";
            RestartSec = 2;
            SocketBindDeny = "any";
            SocketBindAllow = singleton "tcp:${toString cfg.port}";
            IPAddressAllow = fences.loopback;
            IPAddressDeny = "any";
          };
        };

        systemd.user.services.chute-watch = mkIf (cfg.enable && cfg.watchUser != null) {
          description = "Chute Wayland clipboard sync daemon";
          unitConfig.ConditionUser = cfg.watchUser;
          partOf = singleton "graphical-session.target";
          after = singleton "graphical-session.target";
          wantedBy = singleton "graphical-session.target";
          path = [
            cfg.package
            pkgs.wl-clipboard
          ];
          environment = {
            CHUTE_URL = "http://127.0.0.1:${toString cfg.port}";
            CHUTE_TOKEN_FILE = cfg.tokenFile;
            CHUTE_DEVICE = config.networking.hostName;
            CHUTE_DOWNLOADS_DIR = "/home/${cfg.watchUser}/Downloads";
          };
          serviceConfig = {
            ExecStart = "${getExe cfg.package} watch";
            Restart = "on-failure";
            RestartSec = 2;
          };
        };
      };
    };
}
