# libri-publish: puts what Water has live on Libri's Cloudflare Workers, so
# neither goes stale:
# libri.is with its website and every Android release at /android/, and
# app.libri.is with the seat's live site build. publish_libri_sites.sh
# beside this file holds the logic; the Workers' configs and libri.is's
# script sit in libri-publish/.
#
# - It runs after each Libri deploy (libri-deploy's OnSuccess, which an
#   already-live commit also triggers, harmlessly) and after each Android
#   publish (libri-publish-android starts it; polkit lets the seat start
#   this unit and do nothing else to it).
# - The Cloudflare token is root's: systemd hands it to this unit alone as a
#   credential, and the unit runs as a user of its own, so the seat and its
#   workers, which share the seat's uid, never hold it.
# - The release folder belongs to the seat and this unit's group; its APKs
#   are world-readable, and Worker static assets take files up to 25 MiB.
# - The website folder is the same: the seat fills it from the website's
#   source with libri-publish-website, which then starts this unit.
{ self, ... }:
{
  flake.nixosModules.seat = self.nixosModules.libri-publish;
  flake.nixosModules.libri-publish =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe;
      inherit (lib.ship) fences;
      inherit (lib.ship.topology) seat;

      state = "/var/lib/libri-publish";
      website = "/var/lib/libri-website";
      publish = pkgs.writeShellApplication {
        name = "libri-publish";
        runtimeInputs = [
          pkgs.coreutils
          pkgs.wrangler
        ];
        # writeShellApplication prepends runtimeInputs to PATH; neither they
        # nor the unit's default PATH carry sh, so dash is named by store path.
        text = ''
          exec ${getExe pkgs.dash} ${./libri-publish}/publish_libri_sites.sh
        '';
      };
      publishWebsite = pkgs.writeShellApplication {
        name = "libri-publish-website";
        runtimeInputs = singleton pkgs.rsync;
        text = ''
          # Usage: libri-publish-website DIR
          # Makes DIR, the website's built pages, what libri.is serves.
          src=''${1:?usage: libri-publish-website DIR}
          [ -f "$src/index.html" ] || { echo "$src has no index.html" >&2; exit 64; }
          # The folder itself (2750, group libri-publish) keeps others out;
          # what is inside is plain, since the seat is not in that group and
          # the unit may not copy setgid directories.
          rsync -rtL --delete --chmod=D755,F644 "$src"/ ${website}/
          systemctl start libri-publish.service
          echo "published $src to libri.is"
        '';
      };
    in
    {
      environment.systemPackages = singleton publishWebsite;

      users.users.libri-publish = {
        isSystemUser = true;
        group = "libri-publish";
      };
      users.groups.libri-publish = { };

      # The seat copies each signed release here (libri-publish-android).
      systemd.tmpfiles.settings.libri-android."/var/lib/libri-android".d = {
        user = seat.user;
        group = "libri-publish";
        mode = "2750";
      };

      # The seat copies the website's pages here (libri-publish-website).
      systemd.tmpfiles.settings.libri-website.${website}.d = {
        user = seat.user;
        group = "libri-publish";
        mode = "2750";
      };

      systemd.services.libri-deploy.onSuccess = singleton "libri-publish.service";

      systemd.services.libri-publish = {
        description = "Publish Libri's live build to libri.is and app.libri.is";
        restartIfChanged = false;
        environment = {
          HOME = state;
          XDG_CONFIG_HOME = "${state}/config";
          LIBRI_PUBLISH_DIR = "${state}/stage";
          LIBRI_ANDROID_DIR = "/var/lib/libri-android";
          LIBRI_WEBSITE_DIR = website;
          LIBRI_PUBLISH_SITE = "${seat.libriBuild}/web";
          # Not a secret: the account the Workers belong to.
          CLOUDFLARE_ACCOUNT_ID = "fd36658954c6a4df540bc3975d993ba2";
        };
        serviceConfig = lib.ship.hardened.tenant // {
          Type = "oneshot";
          User = "libri-publish";
          Group = "libri-publish";
          StateDirectory = "libri-publish";
          StateDirectoryMode = "0700";
          LoadCredential = singleton "cloudflare:${config.secrets.libri-publish-cloudflare-token.path}";
          ExecStart = lib.meta.getExe publish;
          # The seat's home holds nothing this needs.
          ProtectHome = true;
          IPAddressAllow = [
            "127.0.0.53/32"
            "127.0.0.54/32"
          ];
          IPAddressDeny = fences.internetOnlyDeny;
          # Every APK goes up when Cloudflare holds none of them.
          TimeoutStartSec = "30min";
        };
      };

      security.polkit.extraConfig = ''
        polkit.addRule(function (action, subject) {
          if (action.id == "org.freedesktop.systemd1.manage-units" &&
              action.lookup("unit") == "libri-publish.service" &&
              action.lookup("verb") == "start" &&
              subject.user == "${seat.user}") {
            return polkit.Result.YES;
          }
        });
      '';
    };
}
