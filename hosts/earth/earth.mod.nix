# earth — Framework 13 (7040 AMD) laptop: Hyprland desktop.
{
  self,
  inputs,
  lib,
  ...
}:
{
  imports = lib.lists.singleton (
    lib.ship.host "earth" (
      {
        config,
        lib,
        pkgs,
        ...
      }:
      let
        inherit (lib.lists) singleton;
        inherit (lib.modules) mkAfter mkForce;
        inherit (lib.trivial) importJSON;
      in
      {
        imports = [
          self.nixosModules.desktop
          self.nixosModules.hyprland
          self.nixosModules.dev
          self.nixosModules.gaming
          self.nixosModules.creative
          inputs.nixos-hardware.nixosModules.framework-13-7040-amd
        ];

        primaryUser = "dylan";

        services.displayManager.autoLogin = {
          enable = true;
          user = config.primaryUser;
        };

        nixpkgs.hostPlatform = "x86_64-linux";

        # HARDWARE
        boot.initrd.availableKernelModules = [
          "nvme"
          "xhci_pci"
          "thunderbolt"
          "usb_storage"
          "uas"
          "sd_mod"
        ];
        boot.kernelModules = singleton "kvm-amd";
        hardware.enableRedistributableFirmware = true;
        hardware.cpu.amd.updateMicrocode = true;

        # DISK
        disko.devices.disk.main = {
          device = "/dev/disk/by-id/nvme-WD_BLACK_SN850X_2000GB_24144X801841";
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
              # are free. Bypass dm-crypt workqueues so fast NVMe crypto runs
              # inline instead of bouncing through kcryptd thread pools.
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

        # POWER
        boot.kernelParams = [
          "video.use_native_backlight=1"
          # Expose /sys/class/power_supply/BAT1/charge_control_end_threshold on Framework EC.
          "cros_charge_control.probe_with_fwk_charge_control=1"
          # The hibernation swapfile's physical offset (see the swap block).
          "resume_offset=294525629"
        ];

        # Re-enable Panel Self-Refresh (lossless idle power savings on eDP-1;
        # nixos-hardware disabled it for an older 2024 amdgpu workaround).
        hardware.amdgpu.dcDebugMask.disablePsr = mkForce false;

        # Use the none I/O scheduler for NVMe instead of Zen's kyber default.
        services.udev.extraRules = ''
          ACTION=="add|change", KERNEL=="nvme[0-9]*n[0-9]*", ATTR{queue/scheduler}="none"
        '';

        # Keep heavy Persistent=true maintenance timers from firing on battery,
        # and drop NetworkManager-wait-online (+4.2s boot delay).
        systemd.services = {
          nix-gc.unitConfig.ConditionACPower = true;
          "btrfs-scrub@".unitConfig.ConditionACPower = true;
          fstrim.unitConfig.ConditionACPower = true;
          fwupd-refresh.unitConfig.ConditionACPower = true;
          NetworkManager-wait-online.enable = false;
        };

        boot.kernel.sysctl = {
          "kernel.nmi_watchdog" = 0;
          "kernel.timer_migration" = 1;
        };

        powerManagement.enable = true;
        powerManagement.powertop.enable = true;

        networking.networkmanager.wifi.powersave = true;

        # s2idle drains ~1%/hour, so a closed lid suspends, then after two
        # hours writes the image and powers off. The swapfile below backs
        # the image (NoCOW, created by the swap unit on btrfs); the offset
        # is its physical position from
        # `btrfs inspect-internal map-swapfile -r /swap` — re-derive it if
        # the file is ever recreated.
        swapDevices = singleton {
          device = "/swap";
          size = 32768;
        };
        boot.resumeDevice = "/dev/mapper/cryptroot";
        systemd.sleep.settings.Sleep.HibernateDelaySec = "2h";

        services.logind.settings.Login.HandlePowerKey = "suspend";
        services.logind.settings.Login.HandleLidSwitch = "suspend-then-hibernate";

        # FRAMEWORK QUIRKS
        hardware.framework.enableKmod = mkForce false;
        hardware.sensor.iio.enable = false;
        hardware.fw-fanctrl = {
          enable = true;
          settings.strategyOnDischarging = "laziest";
        };

        # AUDIO + DISPLAY CALIBRATION
        home-manager.users.${config.primaryUser} = {
          services.easyeffects = {
            enable = true;
            preset = "fw13";
            extraPresets.fw13 = importJSON ./fw13-easy-effects.json;
          };
          xdg.dataFile."easyeffects/irs/IR_22ms_27dB_5t_15s_0c.irs".source = ./IR_22ms_27dB_5t_15s_0c.irs;

          # Native panel and desk display layout. The i1Pro 2 profile belongs
          # to the 2.8K panel (EDID id BOE0CB4).
          wayland.windowManager.hyprland.extraConfig = mkAfter ''
            hl.monitor({ output = "DP-10", mode = "3440x1440@179.999", position = "1440x0", scale = 1 })
            hl.monitor({ output = "eDP-1", mode = "2880x1920@120.000", position = "0x0", scale = 2, vrr = 1, icc = "${./BOE0CB4.icc}" })
          '';
        };

        systemd.user.services.ship-shell.environment.KESTREL_INTERNAL_DISPLAY_ICC = "${./BOE0CB4.icc}";

        # SERVICES
        services.syncthing.enable = true;

        # Canon G3070 work printer: use a static PPD with 0.1pt Letter margins
        # and print-scaling=none so Chromium/Brave's default "Fit to printable
        # area" prints Avery 8463 labels 1:1 instead of shrinking to Canon's
        # 94.1% (6.4mm) mechanical box, while keeping nonzero IPP margins so
        # Canon does not engage borderless ~2% overspray.
        services.printing.drivers = singleton (
          pkgs.runCommand "canon-g3070-ppd" { } ''
            install -Dm644 ${./canon-g3070.ppd} "$out/share/cups/model/canon-g3070.ppd"
          ''
        );
        hardware.printers.ensurePrinters = singleton {
          name = "Canon_G3070";
          deviceUri = "ipp://c71296B00000.local:631/ipp/print";
          model = "canon-g3070.ppd";
          description = "Canon G3070";
        };

        # Rotate with `mkpasswd -m yescrypt` into the .age file;
        # users.mutableUsers = false means `passwd` does not stick.
        secrets.dylan-password.file = ./dylan-password.age;
        users.users.${config.primaryUser}.hashedPasswordFile = config.secrets.dylan-password.path;

        system.stateVersion = "26.05";
      }
    )
  );
}
