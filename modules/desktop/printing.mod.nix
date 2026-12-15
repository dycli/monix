# CUPS printing with mDNS discovery on every desktop.
{ self, ... }:
{
  flake.nixosModules.desktop = self.nixosModules.printing;
  flake.nixosModules.printing =
    {
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.modules) mkAfter mkBefore mkMerge;
    in
    {
      services.printing = {
        enable = true;
        # cups-browsed creates flaky implicitclass:// queues that wedge CUPS.
        browsed.enable = false;
        drivers = [
          pkgs.cups-filters
          pkgs.hplip
        ];
      };

      hardware.printers = {
        ensurePrinters = singleton {
          name = "HP_ENVY_4520";
          deviceUri = "ipps://HPF430B94D5601.local:443/ipp/print";
          model = "everywhere";
          description = "HP ENVY 4520";
        };
        ensureDefaultPrinter = "HP_ENVY_4520";
      };

      systemd.services.cups = {
        wants = singleton "avahi-daemon.service";
        after = singleton "avahi-daemon.service";
        # hardware.printers runs `lpadmin -m everywhere` in postStart under
        # `set -e`, which queries the printer over IPP; keep cups.service (and
        # switcharoo) healthy when the printer is asleep/off or a laptop is
        # away from the home LAN.
        postStart = mkMerge [
          (mkBefore "set +e")
          (mkAfter "true")
        ];
      };

      services.avahi = {
        enable = true;
        nssmdns4 = true;
        openFirewall = true;
      };
    };
}
