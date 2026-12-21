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

        publicPort = mkOption {
          type = types.nullOr types.port;
          default = 8987;
          description = "Isolated loopback TCP port serving ONLY /s/* share links and /u/* blind file requests (404 on everything else).";
        };

        publicUrl = mkOption {
          type = types.nullOr types.str;
          default = "https://${cfg.subdomain}.su.is";
          description = "Base URL used when generating public share and file request links.";
        };

        encryptionKeyFile = mkOption {
          type = types.nullOr types.str;
          default = "/var/lib/chute/chunk.key";
          description = "Path to the 32-byte AES-256-GCM chunk encryption key (auto-created 0600 on first start).";
        };

        tailscaleSocket = mkOption {
          type = types.nullOr types.str;
          default = "/run/tailscale/tailscaled.sock";
          description = "Local tailscaled Unix socket for zero-password Tailnet WhoIs browser SSO.";
        };

        adminTailscale = mkOption {
          type = types.nullOr types.str;
          default = null;
          description = "Tailscale login email automatically bound to the owner admin account (user #1).";
        };

        adminTailscaleEnvFile = mkOption {
          type = types.nullOr types.path;
          default = null;
          description = "Optional EnvironmentFile supplying CHUTE_ADMIN_TAILSCALE without hardcoding it in the repo.";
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
          description = "Desktop user running the chute-watch Wayland clipboard + Sync folder user service.";
        };

        syncDir = mkOption {
          type = types.nullOr types.str;
          default = null;
          description = "Optional explicit override for the local folder auto-synced by chute-watch (defaults to /home/<watchUser>/chute/sync under CHUTE_DEFAULT_DIR, overridable via ~/.config/chute/config.toml).";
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
            client_max_body_size 0;
            proxy_buffering off;
            proxy_request_buffering off;
            proxy_read_timeout 3600s;
          '';
        };

        systemd.tmpfiles.settings.chute-android = mkIf cfg.enable {
          "/var/lib/chute-android".d = {
            user = seat.user;
            group = "nginx";
            mode = "0755";
          };
          "/var/lib/chute-extension".d = {
            user = seat.user;
            group = "nginx";
            mode = "0755";
          };
        };

        services.nginx.virtualHosts."${cfg.subdomain}.${config.shipProxy.domain}".locations =
          mkIf cfg.enable
            {
              "/android/" = {
                alias = "/var/lib/chute-android/";
                extraConfig = ''
                  autoindex on;
                  add_header Cache-Control "no-cache";
                  types { application/vnd.android.package-archive apk; }
                '';
              };
              "= /chute.apk" = {
                alias = "/var/lib/chute-android/chute.apk";
                extraConfig = ''
                  default_type application/vnd.android.package-archive;
                  add_header Content-Disposition 'attachment; filename="chute.apk"';
                  add_header Cache-Control "no-cache";
                '';
              };
              "/extension/" = {
                alias = "/var/lib/chute-extension/";
                extraConfig = ''
                  autoindex on;
                  add_header Cache-Control "no-cache";
                  types {
                    application/x-chrome-extension crx;
                    application/x-xpinstall xpi;
                    application/xml xml;
                    application/json json;
                    application/zip zip;
                    text/plain txt;
                  }
                '';
              };
            };

        systemd.services.chute = mkIf cfg.enable {
          description = "Chute cross-device Drop, Sync, Crate, and file sharing server";
          wantedBy = singleton "multi-user.target";
          after =
            singleton "network-online.target" ++ optional (cfg.tailscaleSocket != null) "tailscaled.service";
          wants =
            singleton "network-online.target" ++ optional (cfg.tailscaleSocket != null) "tailscaled.service";
          environment = {
            CHUTE_LISTEN = "127.0.0.1:${toString cfg.port}";
            CHUTE_DATA_DIR = "/var/lib/chute";
            CHUTE_TOKEN_FILE = cfg.tokenFile;
          }
          // optionalAttrs (cfg.publicPort != null) {
            CHUTE_PUBLIC_LISTEN = "127.0.0.1:${toString cfg.publicPort}";
          }
          // optionalAttrs (cfg.publicUrl != null) {
            CHUTE_PUBLIC_URL = cfg.publicUrl;
          }
          // optionalAttrs (cfg.encryptionKeyFile != null) {
            CHUTE_ENCRYPTION_KEY_FILE = cfg.encryptionKeyFile;
          }
          // optionalAttrs (cfg.tailscaleSocket != null) {
            CHUTE_TAILSCALE_SOCKET = cfg.tailscaleSocket;
          }
          // optionalAttrs (cfg.adminTailscale != null) {
            CHUTE_ADMIN_TAILSCALE = cfg.adminTailscale;
          }
          // optionalAttrs (cfg.apkPath != null) {
            CHUTE_APK_PATH = cfg.apkPath;
          };
          serviceConfig =
            lib.ship.hardened.tenant
            // optionalAttrs (cfg.adminTailscaleEnvFile != null) {
              EnvironmentFile = cfg.adminTailscaleEnvFile;
            }
            // {
              User = "chute";
              Group = "chute";
              StateDirectory = "chute";
              StateDirectoryMode = "0750";
              UMask = "0027";
              RestrictAddressFamilies = [
                "AF_UNIX"
                "AF_INET"
                "AF_INET6"
              ];
              ReadOnlyPaths =
                singleton cfg.tokenFile
                ++ optional (cfg.tailscaleSocket != null) "-${lib.dirOf cfg.tailscaleSocket}";
              ExecStart = "${getExe cfg.package} serve";
              Restart = "on-failure";
              RestartSec = 2;
              SocketBindDeny = "any";
              SocketBindAllow =
                singleton "tcp:${toString cfg.port}"
                ++ optional (cfg.publicPort != null) "tcp:${toString cfg.publicPort}";
              IPAddressAllow = fences.loopback;
              IPAddressDeny = "any";
            };
        };

        systemd.user.services.chute-watch = mkIf (cfg.enable && cfg.watchUser != null) {
          description = "Chute Wayland clipboard and Sync folder daemon";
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
            CHUTE_DEFAULT_DIR = "/home/${cfg.watchUser}/chute";
          }
          // optionalAttrs (cfg.syncDir != null) {
            CHUTE_SYNC_DIR = cfg.syncDir;
          };
          serviceConfig = {
            ExecStart = "${getExe cfg.package} watch";
            Restart = "on-failure";
            RestartSec = 2;
          };
        };
      };
    };

  flake.nixosModules.desktop = self.nixosModules.chute-desktop;
  flake.nixosModules.chute-desktop =
    { lib, pkgs, ... }:
    let
      inherit (lib.generators) toJSON;
      inherit (lib.lists) singleton;
      desktopPkg = inputs.chute.packages.${pkgs.stdenv.hostPlatform.system}.desktop;
      nativeHostManifest = toJSON { } {
        name = "is.su.chute";
        description = "Chute Desktop linked Zero-Knowledge Vault unlock host";
        path = "${desktopPkg}/bin/chute-native-host";
        type = "stdio";
        allowed_origins = singleton "chrome-extension://balfohelflingnaaepnkdodogimfbnmm/";
      };
    in
    {
      environment.systemPackages = singleton desktopPkg;
      environment.etc."brave/native-messaging-hosts/is.su.chute.json".text = nativeHostManifest;
      environment.etc."chromium/native-messaging-hosts/is.su.chute.json".text = nativeHostManifest;
    };
}
