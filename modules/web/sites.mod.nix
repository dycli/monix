# The public web role: static sites behind nginx, reached only through an
# outbound Cloudflare tunnel. The host opens no public port: Cloudflare's edge
# holds the certificates and speaks plain HTTP to nginx on loopback, and
# admin access is tailnet-only.
#
# Site content is deliberately not in the store: the site repos build locally
# and rsync to /srv/www/<domain> as the unprivileged `deploy` user.
#
# Only the su.is apex lives here; *.su.is is the tailnet front door.
{ self, ... }:
{
  flake.nixosModules.web = self.nixosModules.sites;
  flake.nixosModules.sites =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) genAttrs listToAttrs nameValuePair;
      inherit (lib.lists) singleton;
      tokenFile = config.web.tunnelTokenFile;

      webRoot = "/srv/www";

      live = [
        "dylanc.com"
        "su.is"
      ];

      redirected = [
        "dylandavid.com"
      ];

      extra = {
        # su.is keeps its small projects under /labs/; their top-level paths
        # redirect there.
        # Its files keep fixed names across deploys, so browsers must
        # revalidate every load (a cheap 304) or they run a stale lab; a file
        # asked for with ?v= is the exception (see $suis_cache below).
        "su.is" = {
          locations."/".extraConfig = "add_header Cache-Control $suis_cache;";
          locations."~ ^/(endgrain|lifespan|liberi)(/|$)".return = "301 /labs$request_uri";
          locations."= /abtree".return = "301 /abtree/";
          # Password-gated family tree gateway running on Water (encrypted disk + inbox).
          locations."/abtree/" = {
            proxyPass = "https://${lib.ship.topology.hostTailnetAddr}/";
            extraConfig = ''
              proxy_ssl_server_name on;
              proxy_ssl_name abtree.su.is;
              proxy_set_header Host abtree.su.is;
              proxy_set_header X-Forwarded-Prefix /abtree;
              proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
              proxy_set_header X-Forwarded-Proto https;
              client_max_body_size 30m;
              add_header X-Robots-Tag "noindex, nofollow" always;
            '';
          };
          # Bearer-authenticated Streamable HTTP MCP bridge running on Water
          # (Grok Bot, Claude, and other remote MCP clients).
          locations."= /mcp" = {
            proxyPass = "https://${lib.ship.topology.hostTailnetAddr}/mcp";
            extraConfig = ''
              proxy_ssl_server_name on;
              proxy_ssl_name mcp.su.is;
              proxy_set_header Host mcp.su.is;
              proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
              proxy_set_header X-Forwarded-Proto https;
              proxy_buffering off;
              proxy_read_timeout 300s;
              add_header X-Robots-Tag "noindex, nofollow" always;
            '';
          };
        };
        # dylanc.com bumps ?v= on every asset change, so versioned URLs cache
        # immutably for a year; HTML and unversioned files stay fresh at the
        # edge with async stale-while-revalidate.
        "dylanc.com" = {
          locations."/" = {
            tryFiles = "$uri $uri.html $uri/index.html =404";
            extraConfig = "add_header Cache-Control $dylanc_cache;";
          };
          locations."/_/".extraConfig = "expires max;";
          extraConfig = "error_page 404 /404.html;";
        };
      };
    in
    {
      options.web.tunnelTokenFile = lib.options.mkOption {
        type = lib.types.nullOr lib.types.path;
        description = "Token of the Cloudflare tunnel that carries the public sites to nginx.";
      };

      options.web.extraVhostsFile = lib.options.mkOption {
        type = lib.types.nullOr lib.types.path;
        default = null;
        description = "Optional host-side nginx config snippet (e.g. agenix-encrypted) included inside the http block for additional vhosts.";
      };

      config = {
        # Cloudflare's edge reaches nginx through this outbound tunnel; its
        # routes (hostname to loopback port) live in the tunnel's remote
        # configuration at Cloudflare.
        systemd.services.web-tunnel = lib.ship.tunnel pkgs {
          description = "Cloudflare Tunnel for the public sites";
          tokenFile = tokenFile;
          backend = "nginx.service";
        };

        services.nginx = {
          enable = true;
          # The tunnel is the only client; nothing listens beyond loopback.
          defaultListen = singleton {
            addr = "127.0.0.1";
            port = 80;
          };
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
            map $arg_v $dylanc_cache {
              "" "public, max-age=60, stale-while-revalidate=86400";
              default "public, max-age=31536000, immutable";
            }
          ''
          + lib.strings.optionalString (config.web.extraVhostsFile != null) ''
            include ${config.web.extraVhostsFile};
          '';

          virtualHosts =
            genAttrs live (
              domain:
              {
                root = "${webRoot}/${domain}";
              }
              // extra.${domain} or { }
            )
            // (
              redirected
              |> map (
                domain:
                nameValuePair domain {
                  serverAliases = singleton "www.${domain}";
                  locations."/".return = "301 https://dylanc.com$request_uri";
                }
              )
              |> listToAttrs
            )
            # www.<domain> answers with a 301 to the bare name, path kept,
            # so the bar drops the www. The scheme is written out: nginx
            # sees plain HTTP from the tunnel, while visitors arrive over
            # HTTPS at Cloudflare's edge.
            // (
              live
              |> map (
                domain:
                nameValuePair "www.${domain}" {
                  locations."/".return = "301 https://${domain}$request_uri";
                }
              )
              |> listToAttrs
            );
        };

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
