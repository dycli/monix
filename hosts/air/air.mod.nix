# air — cloud VPS carrying the internet-facing web role (modules/web/sites).
# No public port: the sites leave through an outbound Cloudflare tunnel and
# everything else rides the tailnet.
#
# Vultr cloud instance, installed via nixos-anywhere from the live ISO.
# Tailscale enrollment is provisioned out of band, not by the flake.
{ self, lib, ... }:
{
  imports = lib.lists.singleton (
    lib.ship.host "air" (
      { config, ... }:
      {
        imports = lib.lists.singleton self.nixosModules.web;

        primaryUser = "aang";

        # Let the seat's deploy account trigger plain (non-fenced) deploys on Air.
        switcharoo.users = [
          config.primaryUser
          "deploy"
        ];
        users.users.deploy.extraGroups = lib.lists.singleton "systemd-journal";

        # Rotate with `mkpasswd -m yescrypt` into the .age file.
        secrets.aang-password.file = ./aang-password.age;
        users.users.${config.primaryUser}.hashedPasswordFile = config.secrets.aang-password.path;

        secrets.air-tunnel-token.file = ./air-tunnel-token.age;
        web.tunnelTokenFile = config.secrets.air-tunnel-token.path;
        systemd.services.web-tunnel.restartTriggers = lib.lists.singleton ./air-tunnel-token.age;

        secrets.air-extra-vhosts = {
          file = ./extra-vhosts.conf.age;
          owner = "nginx";
          group = "nginx";
          mode = "0400";
        };
        web.extraVhostsFile = config.secrets.air-extra-vhosts.path;
        systemd.services.nginx.restartTriggers = lib.lists.singleton ./extra-vhosts.conf.age;

        nixpkgs.hostPlatform = "x86_64-linux";

        # Advertised tailnet exit node; "server" enables the forwarding
        # sysctls. Devices opt in per network from the client.
        services.tailscale.useRoutingFeatures = "server";
        services.tailscale.extraSetFlags = [
          "--advertise-exit-node"
          # Resolve through the local unbound rather than the tailnet's
          # global nameserver, which points back at this host.
          "--accept-dns=false"
        ];

        # The tailnet's global nameserver and the home router's forwarder
        # both point at these addresses.
        resolver.addresses = [
          "100.107.48.89"
          "fd7a:115c:a1e0::5436:305b"
        ];
        # pix.su.is rides a Cloudflare tunnel to the share-only door; the
        # tailnet gets the whole app at Water.
        resolver.records."pix.su.is" = lib.ship.topology.hostTailnetAddr;
        # Air runs with --accept-dns=false (to avoid looping back to itself as
        # the tailnet resolver), so give Unbound Water's MagicDNS record
        # directly so Air can pull from Water's Harmonia binary cache.
        resolver.records.${lib.ship.topology.hostMagicDnsName} = lib.ship.topology.hostTailnetAddr;

        # Vultr instances boot SeaBIOS, so grub carries the BIOS-boot
        # partition below; /boot lives on the root btrfs.
        services.fwupd.enable = false;
        boot.loader.systemd-boot.enable = false;
        boot.loader.grub.enable = true;

        # 1 GB of RAM: zram (core default) takes the pressure first, the
        # on-disk file (NoCOW, created by the swap unit on btrfs) is the
        # overflow.
        swapDevices = lib.lists.singleton {
          device = "/swap";
          size = 2048;
        };

        boot.initrd.availableKernelModules = [
          "virtio_pci"
          "virtio_scsi"
          "virtio_blk"
          "sd_mod"
        ];

        # Unencrypted, unlike the physical hosts: no TPM to seal a key to, and
        # a passphrase would mean console attendance on every reboot.
        disko.devices.disk.main = {
          device = "/dev/vda";
          type = "disk";

          content.type = "gpt";

          content.partitions.boot = {
            priority = 100;
            size = "1M";
            type = "EF02";
          };

          content.partitions.root = {
            priority = 200;
            size = "100%";

            content = {
              type = "btrfs";

              # disko ignores mountOptions on the btrfs content level.
              subvolumes."@" = {
                mountpoint = "/";
                mountOptions = [
                  "noatime"
                  "compress=zstd"
                ];
              };
            };
          };
        };

        system.stateVersion = "26.05";
      }
    )
  );
}
