# The public web role: static sites behind nginx with HTTP-01 certs. The
# ship's one internet-facing surface — the host exposes exactly 80/443 and
# keeps admin access tailnet-only.
#
# Site content is deliberately not in the store: the site repos build locally
# and rsync to /srv/www/<domain> as the unprivileged `deploy` user.
#
# dylanc.com and su.is sit behind Cloudflare's proxy; HTTP-01 still works
# because /.well-known/acme-challenge passes to the origin over plain HTTP.
# Only the su.is apex lives here; *.su.is is the tailnet front door.
{ self, ... }:
{
  flake.nixosModules.web = self.nixosModules.sites;
  flake.nixosModules.sites =
    { lib, ... }:
    let
      inherit (lib.attrsets) genAttrs listToAttrs nameValuePair;
      inherit (lib.lists) singleton;

      webRoot = "/srv/www";

      live = [
        "dylanc.com"
        "su.is"
        "family-hub.example"
      ];

      # Parked domains keep their certs warm and answer 503.
      parked = singleton "alias.example";

      extra = {
        # su.is keeps its small projects under /labs/; the old top-level
        # paths send visitors there.
        # Its files keep fixed names across deploys, so browsers must
        # revalidate every load (a cheap 304) or they run a stale lab; a file
        # asked for with ?v= is the exception (see $suis_cache below).
        "su.is" = {
          locations."~ ^/(endgrain|lifespan|liberi)(/|$)".return = "301 /labs$request_uri";
          extraConfig = "add_header Cache-Control $suis_cache;";
        };
        # lfish writes each file's page as <path>.html and content-hashes
        # everything under /_/.
        "dylanc.com" = {
          locations."/".tryFiles = "$uri $uri.html $uri/index.html =404";
          locations."/_/".extraConfig = "expires max;";
          extraConfig = "error_page 404 /404.html;";
        };
      };
    in
    {
      config = {
        services.nginx = {
          enable = true;
          recommendedTlsSettings = true;
          recommendedGzipSettings = true;
          recommendedOptimisation = true;

          # The labs' pages bump an asset's ?v= whenever the file changes, so
          # a versioned URL never changes content and caches for a year, at
          # Cloudflare's edge as well as in the browser.
          appendHttpConfig = ''
            map $arg_v $suis_cache {
              "" no-cache;
              default "public, max-age=31536000, immutable";
            }
          '';

          virtualHosts =
            genAttrs live (
              domain:
              {
                forceSSL = true;
                enableACME = true;
                root = "${webRoot}/${domain}";
              }
              // extra.${domain} or { }
            )
            // genAttrs parked (domain: {
              forceSSL = true;
              enableACME = true;
              locations."/".return = "503";
            })
            # www.<domain> answers with a 301 to the bare name, path kept,
            # so the bar drops the www. Each has its own cert, since
            # Cloudflare checks the origin's.
            // listToAttrs (
              map (
                domain:
                nameValuePair "www.${domain}" {
                  forceSSL = true;
                  enableACME = true;
                  globalRedirect = domain;
                }
              ) (live ++ parked)
            );
        };

        security.acme.acceptTerms = true;
        security.acme.defaults.email = "dylan@dylandavid.com";

        networking.firewall.allowedTCPPorts = [
          80
          443
        ];

        # The rsync target for the deploy scripts. Tailscale SSH authenticates
        # it against the tailnet policy, so no key material lives here.
        users.groups.deploy = { };
        users.users.deploy = {
          isNormalUser = true;
          description = "site deployments";
          group = "deploy";
        };

        # Deploy owns the trees; 0755 keeps them readable by nginx.
        systemd.tmpfiles.rules =
          singleton "d ${webRoot} 0755 deploy deploy -"
          ++ map (domain: "d ${webRoot}/${domain} 0755 deploy deploy -") live;
      };
    };
}
