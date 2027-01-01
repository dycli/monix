# Household Grocery Optimizer (`https://grocery.su.is`):
#   - Fast mobile-first web app with instant item adding, store trip consolidation,
#     online specialty/bulk sourcing, fridge/pantry photo vision, receipt ingestion,
#     fuzzy expiration tracking, and 1-tap recipe add-ons.
#   - Matrix `#grocery` inbound webhook (`POST /api/inbound`) via `matrix-bridge`.
#   - MCP server (`POST /mcp`) for agent access.
{ self, ... }:
let
  port = 8977;
in
{
  flake.nixosModules.lab = self.nixosModules.grocery;
  flake.nixosModules.grocery =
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
      inherit (lib.ship) fences;

      cfg = config.grocery;

      groceryPkg = pkgs.rustPlatform.buildRustPackage {
        pname = "grocery";
        version = "0.1.0";
        src = ./grocery;
        cargoLock.lockFile = ./grocery/Cargo.lock;
        nativeBuildInputs = [ pkgs.pkg-config ];
        buildInputs = [ pkgs.sqlite ];
        meta.mainProgram = "grocery";
      };
    in
    {
      options.grocery = {
        geminiKeyFile = mkOption {
          type = types.nullOr types.path;
          default = null;
          description = "Path to the Gemini API key file loaded via systemd LoadCredential.";
        };
      };

      config = {
        shipProxy.routes.grocery = {
          inherit port;
        };

        seat.extraMcpServers.grocery = {
          server.url = "https://grocery.su.is/mcp";
        };

        systemd.services.grocery = {
          description = "Household grocery optimizer web app & MCP server";
          wantedBy = singleton "multi-user.target";
          after = [
            "network-online.target"
          ];
          wants = singleton "network-online.target";
          environment = {
            GROCERY_BIND = "127.0.0.1:${toString port}";
            GROCERY_DB = "/var/lib/grocery/grocery.db";
            GROCERY_PUBLIC_URL = "https://grocery.su.is";
          }
          // lib.attrsets.optionalAttrs (cfg.geminiKeyFile != null) {
            GROCERY_GEMINI_KEY_FILE = "/run/credentials/grocery.service/gemini-key";
          };
          serviceConfig = {
            DynamicUser = true;
            StateDirectory = "grocery";
            StateDirectoryMode = "0700";
            LoadCredential = optional (cfg.geminiKeyFile != null) "gemini-key:${cfg.geminiKeyFile}";
            ExecStart = getExe groceryPkg;
            Restart = "always";
            RestartSec = "5s";
            # Loopback for shipProxy/matrix-bridge + public internet for Gemini API.
            IPAddressAllow = fences.loopback;
            IPAddressDeny = fences.internetOnlyDeny;
            NoNewPrivileges = true;
            PrivateTmp = true;
            ProtectSystem = "strict";
            ProtectHome = true;
            MemoryMax = "512M";
          };
        };
      };
    };
}
