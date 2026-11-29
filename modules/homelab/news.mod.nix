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
      inherit (lib.lists) singleton;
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
          default = 8991;
          readOnly = true;
          description = "Loopback port of the assistants' MCP door, at /mcp.";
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
          after = singleton "network-online.target";
          wants = singleton "network-online.target";
          environment = {
            NEWS_LISTEN = "127.0.0.1:${toString port}";
            NEWS_MCP_LISTEN = "127.0.0.1:${toString cfg.mcpPort}";
            NEWS_STATE = "%S/news";
          };
          serviceConfig = lib.ship.hardened.tenant // {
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
          };
        };
      };
    };
}
