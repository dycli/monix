# The unified news, newsletter reader, and situation monitor at
# https://news.<domain> (tailnet only): ./news polls RSS/Atom/JSON feeds and
# live telemetry into SQLite (under /var/lib/news), ingests newsletters via
# API, and serves the reading desk and situation monitor. Its MCP door runs
# on a separate loopback port (`mcpPort`), which nginx does not proxy.
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.news;
  flake.nixosModules.news =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) optionalAttrs;
      inherit (lib.lists) optional singleton;
      inherit (lib.meta) getExe;
      inherit (lib.options) mkOption;
      inherit (lib) types;
      inherit (lib.ship) fences;

      cfg = config.news;
      port = 8990;
      news = lib.ship.rustTool pkgs { src = ./news; };
    in
    {
      options.news = {
        mcpPort = mkOption {
          type = types.port;
          default = 8992;
          readOnly = true;
          description = "Loopback port of the assistants' MCP door, at /mcp.";
        };
        decisionsSocket = mkOption {
          type = types.nullOr types.str;
          default = null;
          description = "Optional Unix socket path for key-proxy Gemini Decisions scoring (POST /v1beta/decisions).";
        };
      };

      config = {
        shipProxy.routes.news.port = port;

        users.users.news = {
          isSystemUser = true;
          group = "news";
        };
        users.groups.news = { };

        systemd.services.news = {
          description = "Unified news, newsletter reader, and situation monitor";
          wantedBy = singleton "multi-user.target";
          after = singleton "network-online.target" ++ optional (cfg.decisionsSocket != null) "nginx.service";
          wants = singleton "network-online.target";
          environment = {
            NEWS_LISTEN = "127.0.0.1:${toString port}";
            NEWS_MCP_LISTEN = "127.0.0.1:${toString cfg.mcpPort}";
            NEWS_STATE = "%S/news";
          }
          // optionalAttrs (cfg.decisionsSocket != null) {
            NEWS_DECISIONS_SOCKET = cfg.decisionsSocket;
          };
          serviceConfig =
            lib.ship.hardened.tenant
            // {
              User = "news";
              Group = "news";
              StateDirectory = "news";
              StateDirectoryMode = "0750";
              ExecStart = getExe news;
              Restart = "on-failure";
              SocketBindDeny = "any";
              SocketBindAllow = [
                "tcp:${toString port}"
                "tcp:${toString cfg.mcpPort}"
              ];
              # Feeds and telemetry on the internet, nginx on loopback; LAN and tailnet stay shut.
              IPAddressAllow = fences.loopback;
              IPAddressDeny = fences.internetOnlyDeny;
            }
            // optionalAttrs (cfg.decisionsSocket != null) {
              RestrictAddressFamilies = [
                "AF_UNIX"
                "AF_INET"
                "AF_INET6"
              ];
              # Needed so kernel POSIX ACL `setfacl -m u:news:x /run/key-proxy`
              # matches the news service's host UID.
              PrivateUsers = false;
            };
        };
      };
    };
}
