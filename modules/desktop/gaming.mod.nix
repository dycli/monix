# Gaming: Steam with Proton-GE, gamescope, and the game launchers. A gaming
# host is a desktop, so this rides alongside the desktop bundle.
{ self, ... }:
{
  flake.nixosModules.gaming =
    { pkgs, lib, ... }:
    {
      programs.steam = {
        enable = true;
        # Translate Steam's XTest desktop input into uinput so Steam Input
        # desktop layouts (e.g. Steam Controller trackpad) work on Wayland.
        extest.enable = true;
        # The 2026 Steam Controller communicates with Steam via hidapi for
        # controller configuration and firmware updates.
        extraPackages = lib.lists.singleton pkgs.hidapi;
        extraCompatPackages = lib.lists.singleton pkgs.proton-ge-bin;
      };
      programs.gamescope.enable = true;

      unfreePackages = [
        "steam"
        "steam-unwrapped"
      ];

      # Prism pins the Minecraft client to the water server's version.
      environment.systemPackages = [
        pkgs.dolphin-emu
        pkgs.pcsx2
        pkgs.prismlauncher
        pkgs.heroic
      ];
    };
}
