# Endgrain's staff schedule at https://endgrain.su.is: ./endgrain lays out
# each week's shifts, posts them, and takes staff requests. Served through
# Air's nginx and web-tunnel so it does not depend on home internet. The app
# asks for a password itself (staff or manager) on every path.
{ self, ... }:
{
  flake.nixosModules.web = self.nixosModules.endgrain;
  flake.nixosModules.endgrain =
    {
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe;
      inherit (lib.ship) fences;

      port = 8980;
      endgrain = lib.ship.rustTool pkgs { src = ./endgrain; };
    in
    {
      users.users.endgrain = {
        isSystemUser = true;
        group = "endgrain";
      };
      users.groups.endgrain = { };

      systemd.services.endgrain = {
        description = "Endgrain's staff schedule";
        wantedBy = singleton "multi-user.target";
        environment = {
          ENDGRAIN_LISTEN = "127.0.0.1:${toString port}";
          ENDGRAIN_STATE = "%S/endgrain";
        };
        serviceConfig = lib.ship.hardened.tenant // {
          User = "endgrain";
          Group = "endgrain";
          StateDirectory = "endgrain";
          ExecStart = getExe endgrain;
          Restart = "on-failure";
          SocketBindDeny = "any";
          SocketBindAllow = singleton "tcp:${toString port}";
          # It talks to nobody; nginx reaches it over loopback.
          IPAddressAllow = fences.loopback;
          IPAddressDeny = "any";
        };
      };

      services.nginx.virtualHosts."endgrain.su.is".locations."/".proxyPass =
        "http://127.0.0.1:${toString port}";
    };
}
