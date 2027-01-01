# fire — gaming desktop: Hyprland like earth, but wall power and a discrete
# Radeon, so none of the laptop's power tuning or Framework quirks apply.
{
  self,
  lib,
  ...
}:
{
  imports = lib.lists.singleton (
    lib.ship.host "fire" (
      { config, ... }:
      {
        imports = [
          self.nixosModules.desktop
          self.nixosModules.hyprland
          self.nixosModules.dev
          self.nixosModules.gaming
          self.nixosModules.creative
          self.nixosModules.davinci-resolve
          self.nixosModules.radeon-7900xtx
          self.nixosModules.inference-radeon-24gb
          self.nixosModules.inference-client
        ];

        primaryUser = "zuko";

        services.displayManager.autoLogin = {
          enable = true;
          user = config.primaryUser;
        };

        nixpkgs.hostPlatform = "x86_64-linux";

        # HARDWARE
        boot.initrd.availableKernelModules = [
          "nvme"
          "xhci_pci"
          "ahci"
          "usbhid"
          "usb_storage"
          "sd_mod"
        ];
        boot.kernelModules = [
          "kvm-amd"
          "tcp_bbr"
        ];
        boot.kernel.sysctl = {
          "net.core.default_qdisc" = "fq";
          "net.ipv4.tcp_congestion_control" = "bbr";
        };

        hardware.enableRedistributableFirmware = true;
        hardware.cpu.amd.updateMicrocode = true;
        hardware.amdgpu.opencl.enable = true;

        # Large cores are logged, not kept, and old ones go past 2G in all.
        systemd.coredump.settings.Coredump = {
          ProcessSizeMax = "1G";
          ExternalSizeMax = "1G";
          MaxUse = "2G";
        };

        # The display advertises its native mode; Hyprland owns the output
        # directly and enables fullscreen-only Adaptive Sync on it.
        home-manager.users.${config.primaryUser}.wayland.windowManager.hyprland.extraConfig =
          lib.modules.mkAfter ''
            -- The ASPEED management output otherwise creates an unseen desktop.
            hl.monitor({ output = "VGA-1", disabled = true })
            -- Fullscreen-only VRR keeps desktop locked at native refresh and
            -- avoids idle VRR/LFC blanking flashes on Radeon 7900 XTX.
            hl.monitor({ output = "DP-1", mode = "preferred", position = "auto", scale = 1, vrr = 2 })
            -- Auto HDR switches the DP-1 signal on every fullscreen toggle;
            -- the monitor resyncs, blanking the picture and audio briefly.
            hl.config({ render = { cm_auto_hdr = 0 } })
          '';

        # DISK
        disko.devices.disk.main = {
          device = "/dev/disk/by-id/ata-Samsung_SSD_870_EVO_2TB_S6PNNS0W206576T";
          type = "disk";

          content.type = "gpt";

          content.partitions.boot = {
            priority = 100;
            size = "1G";
            type = "EF00";

            content = {
              type = "filesystem";
              format = "vfat";
              mountpoint = "/boot";
              mountOptions = [
                "fmask=0077"
                "dmask=0077"
              ];
            };
          };

          content.partitions.luks = {
            priority = 200;
            size = "100%";

            content = {
              type = "luks";
              name = "cryptroot";

              # Without discards an SSD under LUKS never learns which blocks
              # are free. Bypass dm-crypt workqueues for lower I/O latency.
              settings = {
                allowDiscards = true;
                bypassWorkqueues = true;
              };

              content = {
                type = "btrfs";
                subvolumes."@" = {
                  mountpoint = "/";
                  mountOptions = [
                    "noatime"
                    "compress=zstd:1"
                  ];
                };
              };
            };
          };
        };

        # Both installed OS disks use disko's default partition labels.
        fileSystems."/boot".device = lib.modules.mkForce "/dev/disk/by-uuid/5D88-6860";
        boot.initrd.luks.devices.cryptroot.device =
          lib.modules.mkForce "/dev/disk/by-uuid/0d38f79d-75f3-43c9-aad9-49f70c2e54e5";

        # GAMING
        programs.gamemode.enable = true;

        # Rotate with `mkpasswd -m yescrypt` into the .age file;
        # users.mutableUsers = false means `passwd` does not stick.
        secrets.zuko-password.file = ./zuko-password.age;
        users.users.${config.primaryUser}.hashedPasswordFile = config.secrets.zuko-password.path;

        system.stateVersion = "26.05";
      }
    )
  );
}
