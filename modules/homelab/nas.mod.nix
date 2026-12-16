# The NAS: service data lives on the encrypted Btrfs SSD (hosts/water/
# nas-storage.nix) and is bind-mounted back at each service's own path,
# so no service knows it moved. One Samba share, tailnet-only, exports
# /srv/storage/shared.
#
# Each night the backup pauses only Immich, dumps its PostgreSQL database,
# takes read-only Btrfs snapshots of the SSD and of the OS subvolume (for
# the state still on the OS disk: Matrix, Home Assistant, Minecraft,
# Prowlarr, Seerr, Libri and its seat, money, KeePass) and sends both to
# the encrypted Restic repository on the 8-TB HDD. A backup counts only once
# its own restore checks pass; Sunday maintenance prunes and reads back 5%
# of the data.
# The repository is inside this machine: it covers a dead SSD, not a dead
# machine. When `nas.offsiteRcloneConfigFile` is set, a decoupled nightly
# job mirrors the already-encrypted Restic repository to Google Drive.
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.nas;
  flake.nixosModules.nas =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) genAttrs listToAttrs nameValuePair;
      inherit (lib.lists)
        concatMap
        optional
        singleton
        unique
        ;
      inherit (lib.modules) mkForce mkIf;
      inherit (lib.options) mkOption;
      inherit (lib.strings)
        concatMapStringsSep
        concatStringsSep
        escapeShellArg
        escapeShellArgs
        ;
      inherit (lib) types;
      layout = import ./nas/layout.nix;
      services = unique (concatMap (item: item.services) layout);
      offsiteEnabled = config.nas.offsiteRcloneConfigFile != null;

      # State on the OS disk that no rebuild can recreate, relative to /.
      osPaths = [
        "var/lib/private/tuwunel"
        "var/lib/hass"
        "var/lib/libri"
        "var/lib/libri-core"
        "var/lib/libri-gateway"
        "var/lib/bridge"
        "var/lib/money"
        "var/lib/news"
        "var/lib/learn"
        "var/lib/play-saves"
        "var/lib/private/prowlarr"
        "var/lib/private/seerr"
        "var/lib/suki"
        "var/lib/suki-core"
        "var/lib/suki-config"
        "var/lib/suki-gateway"
        "var/lib/hippo2-suki"
        "var/lib/yeoman-pages"
        "var/lib/abtree"
        "var/lib/keepass"
        "srv/minecraft"
      ];

      backup = pkgs.writeShellApplication {
        name = "nas-backup";
        runtimeInputs = [
          pkgs.coreutils
          pkgs.util-linux
          pkgs.systemd
          pkgs.btrfs-progs
          pkgs.restic
          pkgs.diffutils
          config.services.postgresql.package
        ];
        text = ''
          sources=(${escapeShellArgs (map (item: item.path) layout)})
          directories=(${escapeShellArgs (map (item: item.directory) layout)})
          os_paths=(${escapeShellArgs osPaths})
          immich_database=${escapeShellArg config.services.immich.database.name}
          export RESTIC_REPOSITORY=/srv/backup/restic
          export RESTIC_PASSWORD_FILE=/var/lib/nas/restic-password
          export RESTIC_CACHE_DIR=/var/cache/restic-nas
        ''
        + lib.strings.fileContents ./nas/backup.sh;
      };

      offsite = pkgs.writeShellApplication {
        name = "nas-backup-offsite";
        runtimeInputs = [
          pkgs.coreutils
          pkgs.util-linux
          pkgs.rclone
        ];
        text = ''
          offsite_rclone_config=${escapeShellArg config.nas.offsiteRcloneConfigFile}
        ''
        + lib.strings.fileContents ./nas/offsite.sh;
      };
    in
    {
      options.nas.offsiteRcloneConfigFile = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Path to the decrypted rclone.conf for off-site mirroring of the encrypted Restic repository.";
      };

      config = {
        environment.systemPackages = [
          backup
          pkgs.restic
        ]
        ++ optional offsiteEnabled offsite;
        # Restored alongside the data so a restore knows where each
        # directory belongs.
        environment.etc."nas/layout".text =
          layout |> concatMapStringsSep "\n" (item: "${item.path} ${item.directory}");

        fileSystems =
          layout
          |> map (
            item:
            nameValuePair item.path {
              device = "/srv/storage/${item.directory}";
              fsType = "none";
              options = [
                "bind"
                "nofail"
                "x-systemd.requires-mounts-for=/srv/storage"
              ];
            }
          )
          |> listToAttrs;

        services.samba = {
          enable = true;
          nmbd.enable = false;
          winbindd.enable = false;
          openFirewall = false;
          settings = {
            global = {
              "server string" = "Water storage";
              "server min protocol" = "SMB2_10";
              "map to guest" = "Never";
              "hosts allow" = "127.0.0.1 ::1 ${lib.ship.fences.tailnet} fd7a:115c:a1e0::/48";
              "hosts deny" = "ALL";
              "load printers" = "no";
              "printing" = "bsd";
              "printcap name" = "/dev/null";
            };
            storage = {
              path = "/srv/storage/shared";
              "valid users" = config.primaryUser;
              "read only" = "no";
              "guest ok" = "no";
              "create mask" = "0600";
              "directory mask" = "0700";
            };
          };
        };

        systemd.services =
          (genAttrs services (name: {
            unitConfig.RequiresMountsFor =
              layout
              |> lib.lists.filter (item: lib.lists.elem name item.services)
              |> map (item: item.path)
              |> concatStringsSep " ";
            bindsTo = singleton "srv-storage.mount";
            after = singleton "srv-storage.mount";
          }))
          // {
            samba-smbd = {
              unitConfig.RequiresMountsFor = mkForce "/var/lib/samba /srv/storage";
              bindsTo = singleton "srv-storage.mount";
              after = singleton "srv-storage.mount";
            };
            nas-backup = {
              description = "Snapshot NAS services and back up to the 8-TB disk";
              unitConfig.RequiresMountsFor = "/srv/storage /srv/storage-snapshots /srv/backup";
              after = singleton "postgresql.target";
              serviceConfig = {
                Type = "oneshot";
                ExecStart = lib.meta.getExe backup;
                TimeoutStartSec = "infinity";
                UMask = "0077";
                Nice = 10;
                IOSchedulingClass = "idle";
              };
            };
            nas-backup-maintenance = {
              description = "Prune and check the NAS backup repository";
              unitConfig.RequiresMountsFor = "/srv/backup";
              serviceConfig = {
                Type = "oneshot";
                ExecStart = "${lib.meta.getExe backup} maintenance";
                TimeoutStartSec = "infinity";
                UMask = "0077";
                Nice = 15;
                IOSchedulingClass = "idle";
              };
            };
            nas-backup-offsite = mkIf offsiteEnabled {
              description = "Mirror the encrypted Restic repository off-site to Google Drive";
              unitConfig.RequiresMountsFor = "/srv/backup";
              after = [
                "network-online.target"
                "nas-backup.service"
              ];
              wants = singleton "network-online.target";
              serviceConfig = {
                Type = "oneshot";
                ExecStart = lib.meta.getExe offsite;
                TimeoutStartSec = "infinity";
                UMask = "0077";
                Nice = 15;
                IOSchedulingClass = "idle";
              };
            };
          };
        systemd.timers.nas-backup = {
          wantedBy = singleton "timers.target";
          timerConfig = {
            OnCalendar = "*-*-* 03:30:00";
            Persistent = true;
          };
        };
        systemd.timers.nas-backup-maintenance = {
          wantedBy = singleton "timers.target";
          timerConfig = {
            OnCalendar = "Sun *-*-* 12:00:00";
            Persistent = true;
          };
        };
        systemd.timers.nas-backup-offsite = mkIf offsiteEnabled {
          wantedBy = singleton "timers.target";
          timerConfig = {
            OnCalendar = "*-*-* 05:00:00";
            Persistent = true;
            RandomizedDelaySec = "15m";
          };
        };
      };
    };
}
