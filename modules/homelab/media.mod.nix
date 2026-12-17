# Jellyfin, Seerr and the Usenet automation chain (Sonarr, Radarr,
# Bazarr, Prowlarr, SABnzbd), tailnet-only. Indexer and *arr wiring is
# web-UI state. downloads/ and library/ share one filesystem so *arr
# imports hardlink.
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.media;
  flake.nixosModules.media =
    {
      config,
      lib,
      ...
    }:
    let
      inherit (lib) types;
      inherit (lib.lists) singleton;
      inherit (lib.modules) mkForce mkIf;
      inherit (lib.options) mkOption;

      cfg = config.media;
      inherit (lib.ship) fences hardened;

      mediaRoot = "/srv/media";

      # The internet is in neither list and so falls through allowed.
      egressFence = {
        IPAddressAllow = fences.loopback ++ singleton fences.tailnet;
        # 127.0.0.0/8 is denied explicitly: this deny is not "any", so the
        # seat plane outside fences.loopback would otherwise be allowed.
        IPAddressDeny = fences.privateRanges ++ singleton "127.0.0.0/8";
      };
    in
    {
      options.media = {
        sabnzbdSecretsFile = mkOption {
          type = types.nullOr types.str;
          default = null;
          description = ''
            Path to an agenix-decrypted INI (readable by the sabnzbd user)
            merged over the declarative SABnzbd settings at unit start.
            Carries misc.api_key / misc.nzb_key and the Usenet provider
            credentials (servers.newshosting.username/password).
          '';
        };
      };

      config = {
        shipProxy.routes = {
          sab.port = 8080;
          radarr.port = 7878;
          sonarr.port = 8989;
          bazarr.port = 6767;
          prowlarr.port = 9696;
          fin.port = 8096;
          q.port = config.services.seerr.port;
        };

        unfreePackages = singleton "unrar";

        # Prowlarr is excluded: it only brokers indexer searches.
        users.groups.media = { };

        systemd.tmpfiles.rules = [
          "d ${mediaRoot} 2775 root media -"
          "d ${mediaRoot}/downloads 2775 sabnzbd media -"
          "d ${mediaRoot}/downloads/incomplete 2775 sabnzbd media -"
          "d ${mediaRoot}/downloads/complete 2775 sabnzbd media -"
          "d ${mediaRoot}/library 2775 root media -"
          "d ${mediaRoot}/library/movies 2775 root media -"
          "d ${mediaRoot}/library/tv 2775 root media -"
          "d ${mediaRoot}/books 2775 root media -"
        ];

        services.sonarr = {
          enable = true;
          group = "media";
          openFirewall = false;
        };
        services.radarr = {
          enable = true;
          group = "media";
          openFirewall = false;
        };

        services.bazarr = {
          enable = true;
          group = "media";
          openFirewall = false;
        };

        services.prowlarr = {
          enable = true;
          openFirewall = false;
        };

        # The ini is read-only, stamped from Nix on every start
        # (allowConfigWrite defaults off at stateVersion >= 26.05), so the
        # web UI cannot save settings and all of it must be declared here.
        services.sabnzbd = {
          enable = true;
          group = "media";
          openFirewall = false;

          secretFiles = mkIf (cfg.sabnzbdSecretsFile != null) (singleton cfg.sabnzbdSecretsFile);

          settings.misc = {
            # The tailnet counts as LOCAL, so the UI answers it while
            # non-local access stays denied.
            host = "0.0.0.0";
            local_ranges = "127.0.0.1, ::1, ${fences.tailnet}";
            inet_exposure = 0;

            # SABnzbd rejects Host headers it does not know.
            host_whitelist = lib.strings.concatStringsSep ", " (singleton "sab.${config.shipProxy.domain}");

            # Group-readable so the *arr importers can hardlink.
            download_dir = "${mediaRoot}/downloads/incomplete";
            complete_dir = "${mediaRoot}/downloads/complete";
            permissions = "775";
          };

          # username/password merge in from the secrets INI.
          settings.servers.newshosting = {
            name = "newshosting";
            displayname = "Newshosting";
            host = "news.newshosting.com";
            port = 563;
            ssl = true;
            connections = 30;
            enable = true;
          };
        };

        services.jellyfin = {
          enable = true;
          group = "media";
          openFirewall = false; # tailnet-only (web/API on :8096)
        };
        # VAAPI transcode must also be selected in Jellyfin's dashboard
        # under Playback, with /dev/dri/renderD128.
        users.users.jellyfin.extraGroups = [
          "render"
          "video"
        ];

        # Seerr: one request page over Sonarr and Radarr, signed in with
        # Jellyfin accounts, so anyone in the house can ask for a title.
        # Wired to the three of them from its own setup page.
        services.seerr.enable = true;

        systemd.services.prowlarr.serviceConfig = egressFence;
        systemd.services.seerr.serviceConfig = egressFence;
        systemd.services.jellyfin.serviceConfig = egressFence;

        # The media group lets every service write the whole tree, so each
        # unit is narrowed to the paths its job needs. SABnzbd also takes the
        # vendor preset, shipping no isolation of its own.
        systemd.services.sabnzbd.serviceConfig =
          egressFence
          // hardened.vendor
          // {
            ReadWritePaths = singleton "${mediaRoot}/downloads";
          };
        # Bazarr's module ships its own hardening but only ProtectSystem=full.
        systemd.services.bazarr.serviceConfig = egressFence // {
          ProtectSystem = mkForce "strict";
          ReadWritePaths = [
            "${mediaRoot}/library"
            "/var/lib/bazarr" # its dataDir; the module declares no StateDirectory
          ];
        };
        systemd.services.sonarr.serviceConfig = egressFence // {
          ProtectSystem = "strict";
          ReadWritePaths = [
            "${mediaRoot}/downloads"
            "${mediaRoot}/library/tv"
          ];
        };
        systemd.services.radarr.serviceConfig = egressFence // {
          ProtectSystem = "strict";
          ReadWritePaths = [
            "${mediaRoot}/downloads"
            "${mediaRoot}/library/movies"
            # Radarr's module declares no StateDirectory (sonarr's does),
            # so strict mode makes its dataDir read-only unless named here.
            "/var/lib/radarr"
          ];
        };
        # Jellyfin gets no ProtectSystem=strict + ReadOnlyPaths: its "save
        # artwork into media folders" setting is web-UI state invisible
        # here, and read-only breaks artwork silently when it is on.
      };
    };
}
