# The tailnet's filtering resolver: Unbound forwarding over TLS to Quad9,
# with the hagezi Pro blocklist applied as a response policy zone. Tailnet
# devices reach it through the tailnet's global nameserver entry; LAN-only
# devices reach it through the home router, which forwards here.
#
# The blocklist is fetched from hagezi's GitLab mirror — the canonical
# GitHub repository is periodically locked by fraud-detection false
# positives — and unbound refreshes it on the zone's SOA timers (12h),
# persisting the last copy in the state directory. Until the first fetch
# completes the resolver answers unfiltered.
{ self, ... }:
{
  flake.nixosModules.web = self.nixosModules.resolver;
  flake.nixosModules.resolver =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) mapAttrsToList;
      inherit (lib.lists) optional singleton;
      inherit (lib.options) mkOption;
      inherit (lib) types;
      inherit (lib.ship) fences;

      cfg = config.resolver;

      # Passthru zone consulted before the blocklist: across rpz zones the
      # first match wins, in configuration order. Zone records must start
      # at column 0 — leading whitespace continues the previous owner.
      allowZone = pkgs.writeText "allow.rpz.zone" (
        ''
          $TTL 3600
          @ SOA localhost. root.localhost. 1 43200 3600 259200 3600
            NS localhost.
        ''
        + (
          cfg.allow
          |> lib.strings.concatMapStrings (d: ''
            ${d} CNAME rpz-passthru.
            *.${d} CNAME rpz-passthru.
          '')
        )
      );
    in
    {
      options.resolver = {

        addresses = mkOption {
          type = types.listOf types.str;
          description = "Tailnet addresses to serve on, alongside loopback.";
        };

        allow = mkOption {
          type = types.listOf types.str;
          default = [ ];
          description = "Domains exempted from the blocklist, subdomains included.";
        };

        records = mkOption {
          type = types.attrsOf types.str;
          default = { };
          example = {
            "pix.example.com" = "100.64.0.1";
          };
          description = ''
            Names answered with a tailnet address here instead of their
            public record: a service whose public name rides a tunnel to a
            narrower door, while the tailnet gets the whole thing.
          '';
        };
      };

      config = {
        services.unbound = {
          enable = true;

          settings = {
            server = {
              interface = [
                "127.0.0.1"
                "::1"
              ]
              ++ cfg.addresses;

              access-control = [
                "127.0.0.0/8 allow"
                "::1/128 allow"
                "${fences.tailnet} allow"
                # Tailscale's fixed ULA range.
                "fd7a:115c:a1e0::/48 allow"
              ];

              # respip implements RPZ; it is not in unbound's default set.
              module-config = ''"respip validator iterator"'';

              # Strip private addresses from upstream answers (rebind
              # protection) — except under su.is, whose tailnet front door
              # publishes CGNAT addresses in public DNS by design.
              private-address = fences.privateRanges ++ singleton fences.tailnet;
              private-domain = ''"su.is"'';
              local-data = cfg.records |> mapAttrsToList (name: addr: ''"${name}. A ${addr}"'');

              prefetch = true;
              # Answer from stale cache (up to a day) when upstream is
              # unreachable rather than failing the query.
              serve-expired = true;
              serve-expired-ttl = 86400;
              # Remember a missing name for at most a minute, so a record
              # just added upstream (a new site, say) appears at once instead
              # of after the zone's 30-minute negative TTL.
              cache-max-negative-ttl = 60;

              rrset-cache-size = "32m";
              msg-cache-size = "16m";

              hide-identity = true;
              hide-version = true;
            };

            rpz =
              optional (cfg.allow != [ ]) {
                name = "allow.rpz";
                zonefile = "${allowZone}";
              }
              ++ [
                {
                  name = "hagezi.pro.rpz";
                  url = "https://gitlab.com/hagezi/mirror/-/raw/main/dns-blocklists/rpz/pro.txt";
                  zonefile = "${config.services.unbound.stateDir}/hagezi-pro.rpz.zone";
                }
                # Malware, phishing, scam, and C2 threat intelligence feed.
                {
                  name = "hagezi.tif.rpz";
                  url = "https://gitlab.com/hagezi/mirror/-/raw/main/dns-blocklists/rpz/tif.medium.txt";
                  zonefile = "${config.services.unbound.stateDir}/hagezi-tif.rpz.zone";
                }
                # Public DoH servers, so clients with hardcoded DoH cannot
                # resolve their way around the filter.
                {
                  name = "hagezi.doh.rpz";
                  url = "https://gitlab.com/hagezi/mirror/-/raw/main/dns-blocklists/rpz/doh.txt";
                  zonefile = "${config.services.unbound.stateDir}/hagezi-doh.rpz.zone";
                }
              ];

            forward-zone = [
              {
                name = ".";
                forward-tls-upstream = true;
                forward-addr = [
                  "9.9.9.9@853#dns.quad9.net"
                  "149.112.112.112@853#dns.quad9.net"
                  "2620:fe::fe@853#dns.quad9.net"
                  "2620:fe::9@853#dns.quad9.net"
                ];
              }
            ];
          };
        };
      };
    };
}
