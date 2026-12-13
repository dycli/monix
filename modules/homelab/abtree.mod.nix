# Password-gated family gateway and contribution inbox for Arthur Cleary's
# Family Tree & Migration Atlas: served on the tailnet at https://abtree.su.is
# and proxied from Air at https://su.is/abtree/.
#
# Reads the built static atlas from /var/lib/labs/arthur-tree (deployed via
# ~/hold/sites/labs/deploy) and stores password hashes, sessions, notes, and
# uploaded family scans under /var/lib/abtree on Water's encrypted storage.
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.abtree;
  flake.nixosModules.abtree =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.lists) optional singleton;
      inherit (lib.meta) getExe;
      inherit (lib.options) mkOption;
      inherit (lib) types;
      inherit (lib.ship) fences topology;

      cfg = config.abtree;
      port = 8982;
      siteDir = "/var/lib/labs/arthur-tree";
      abtree = lib.ship.rustTool pkgs { src = ./abtree; };
    in
    {
      options.abtree.anthropicKeyFile = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Host path to the Anthropic API key passed to abtree via systemd LoadCredential.";
      };

      config = {
        shipProxy.routes.abtree = {
          inherit port;
          proxyExtra = ''
            client_max_body_size 30m;
          '';
        };

        users.users.abtree = {
          isSystemUser = true;
          group = "abtree";
          # /var/lib/labs is 2750 bridge:labs; joining labs grants read access to the atlas
          # without exposing nginx-readable secrets such as /var/lib/acme keys.
          extraGroups = singleton "labs";
        };
        users.groups.abtree.members = singleton topology.seat.user;

        # Canonical genealogy SQLite archive & primary scans live on Water's
        # encrypted Btrfs SSD so nightly Restic backups cover them automatically.
        systemd.tmpfiles.rules = singleton "d /srv/storage/ancestry 0750 ${topology.seat.user} ${topology.seat.user} -";

        systemd.services.abtree = {
          description = "Password-gated family tree gateway and contribution inbox";
          wantedBy = singleton "multi-user.target";
          after = singleton "network-online.target";
          wants = singleton "network-online.target";
          environment = {
            ABTREE_LISTEN = "127.0.0.1:${toString port}";
            ABTREE_STATE = "%S/abtree";
            ABTREE_SITE_DIR = siteDir;
          };
          serviceConfig = lib.ship.hardened.tenant // {
            User = "abtree";
            Group = "abtree";
            StateDirectory = "abtree";
            StateDirectoryMode = "0750";
            UMask = "0027";
            ReadOnlyPaths = singleton siteDir;
            InaccessiblePaths = singleton "/var/lib/acme";
            LoadCredential = optional (cfg.anthropicKeyFile != null) "anthropic-key:${cfg.anthropicKeyFile}";
            ExecStart = getExe abtree;
            Restart = "on-failure";
            SocketBindDeny = "any";
            SocketBindAllow = singleton "tcp:${toString port}";
            # Nginx on loopback and Claude API over public HTTPS; LAN and tailnet stay shut.
            IPAddressAllow = fences.loopback;
            IPAddressDeny = fences.internetOnlyDeny;
          };
        };
      };
    };
}
