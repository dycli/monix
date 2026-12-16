# Two-way MCP bridge between external AI assistants (Grok Bot, Claude) and Libri
# on Water:
#   - External Bearer-authenticated Streamable HTTP MCP door at 127.0.0.1:8984,
#     served on the tailnet as https://mcp.su.is and proxied from Air as
#     https://su.is/mcp (exposes message_bridge, read-only hippo2, read-only wiki).
#   - Loopback Libri MCP door at 127.0.0.1:8985/mcp wired into Bridge's libri.toml
#     (exposes message_grokbot and grokbot_status via Grok Bot's routine webhook).
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.bridge-mcp;
  flake.nixosModules.bridge-mcp =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) removeAttrs;
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe getExe';
      inherit (lib.options) mkOption;
      inherit (lib.strings) escapeShellArg;
      inherit (lib) types;
      inherit (lib.ship) fences topology;

      cfg = config.bridgeMcp;
      port = 8984;
      core = "${topology.seat.libriBuild}/bin/libri-core";
      hippo2Bin = getExe config.services.hippo2.finalPackage;
      bridgeMcpBin = pkgs.writeShellApplication {
        name = "bridge-mcp";
        runtimeInputs = singleton pkgs.python3;
        text = ''
          exec python3 ${./bridge-mcp.py} "$@"
        '';
      };
      grokbotSend = pkgs.writeShellApplication {
        name = "grokbot-send";
        runtimeInputs = singleton pkgs.python3;
        text = ''
          exec python3 ${./bridge-mcp.py} send "$@"
        '';
      };
    in
    {
      options.bridgeMcp = {
        localMcpPort = mkOption {
          type = types.port;
          default = 8985;
          readOnly = true;
          description = "Loopback port of Bridge's outbound Grok Bot MCP door, at /mcp.";
        };
        tokenFile = mkOption {
          type = types.str;
          default = "/var/lib/bridge-mcp/libri.token";
          readOnly = true;
          description = "Libri core credential minted by bridge-mcp-bootstrap for inbound delivery.";
        };
        bearerTokenFile = mkOption {
          type = types.str;
          default = "/var/lib/bridge-mcp/bearer.token";
          readOnly = true;
          description = "Bearer token authenticating external MCP clients on https://su.is/mcp.";
        };
        webhookConfigFile = mkOption {
          type = types.str;
          default = "/var/lib/bridge-mcp/grokbot-webhook.json";
          readOnly = true;
          description = "JSON file with {url, token} for Grok Bot's inbound routine webhook.";
        };
      };

      config = {
        shipProxy.routes.mcp = {
          inherit port;
          proxyExtra = ''
            proxy_buffering off;
            proxy_read_timeout 300s;
          '';
        };

        environment.systemPackages = singleton grokbotSend;

        systemd.services.bridge-mcp-bootstrap = {
          description = "Mint Libri core credential and external Bearer token for bridge-mcp";
          wantedBy = singleton "multi-user.target";
          after = singleton "libri-core.service";
          wants = singleton "libri-core.service";
          before = singleton "bridge-mcp.service";
          unitConfig = {
            ConditionFileIsExecutable = core;
          };
          serviceConfig = {
            Type = "oneshot";
            RemainAfterExit = true;
          };
          script = ''
            set -euo pipefail
            ${getExe' pkgs.coreutils "install"} -d -m 0700 -o ${escapeShellArg topology.seat.user} -g hippo2 /var/lib/bridge-mcp

            if [ ! -s ${escapeShellArg cfg.bearerTokenFile} ]; then
              tmp=$(${getExe' pkgs.coreutils "mktemp"} /var/lib/bridge-mcp/.bearer.XXXXXX)
              umask 077
              ${getExe pkgs.python3} -c 'import secrets; print(secrets.token_urlsafe(32))' > "$tmp"
              ${getExe' pkgs.coreutils "chown"} ${escapeShellArg topology.seat.user}:hippo2 "$tmp"
              ${getExe' pkgs.coreutils "chmod"} 0600 "$tmp"
              ${getExe' pkgs.coreutils "mv"} -f "$tmp" ${escapeShellArg cfg.bearerTokenFile}
            fi

            if [ ! -s ${escapeShellArg cfg.tokenFile} ]; then
              run_core() {
                ${getExe' pkgs.util-linux "runuser"} -u ${escapeShellArg topology.seat.user} -- \
                  ${core} --runtime-dir /run/libri-core --data-dir /var/lib/libri-core "$@"
              }
              run_core credential revoke bridge-mcp >/dev/null 2>&1 || true
              token=$(run_core --json credential add bridge-mcp --scope read,operate --reach all | ${getExe pkgs.jq} -er .token)
              tmp=$(${getExe' pkgs.coreutils "mktemp"} /var/lib/bridge-mcp/.libri.token.XXXXXX)
              umask 077
              printf '%s\n' "$token" > "$tmp"
              ${getExe' pkgs.coreutils "chown"} ${escapeShellArg topology.seat.user}:hippo2 "$tmp"
              ${getExe' pkgs.coreutils "chmod"} 0600 "$tmp"
              ${getExe' pkgs.coreutils "mv"} -f "$tmp" ${escapeShellArg cfg.tokenFile}
            fi
          '';
        };

        systemd.services.bridge-mcp = {
          description = "Two-way MCP bridge between external assistants and Libri";
          wantedBy = singleton "multi-user.target";
          after = [
            "network-online.target"
            "libri-core.service"
            "hippo2.service"
            "bridge-mcp-bootstrap.service"
          ];
          wants = [
            "network-online.target"
            "bridge-mcp-bootstrap.service"
          ];
          environment = {
            BRIDGE_MCP_LISTEN = "127.0.0.1:${toString port}";
            BRIDGE_MCP_LOCAL_LISTEN = "127.0.0.1:${toString cfg.localMcpPort}";
            BRIDGE_MCP_BEARER_TOKEN_FILE = cfg.bearerTokenFile;
            BRIDGE_MCP_LIBRI_SOCKET = "/run/libri-core/client.sock";
            BRIDGE_MCP_LIBRI_TOKEN_FILE = cfg.tokenFile;
            BRIDGE_MCP_WEBHOOK_CONFIG_FILE = cfg.webhookConfigFile;
            BRIDGE_MCP_HIPPO2_BIN = hippo2Bin;
            HIPPO2_HOME = "/srv/storage/hippo2";
            BRIDGE_MCP_WIKI_DIR = "/var/lib/libri/wiki";
          };
          serviceConfig =
            removeAttrs lib.ship.hardened.tenant [
              "PrivateUsers"
            ]
            // {
              User = topology.seat.user;
              Group = "hippo2";
              SupplementaryGroups = singleton "libri-clients";
              StateDirectory = "bridge-mcp";
              StateDirectoryMode = "0700";
              ReadOnlyPaths = [
                "/srv/storage/hippo2"
                "/var/lib/libri/wiki"
              ];
              ExecStart = getExe bridgeMcpBin;
              Restart = "on-failure";
              RestartSec = 5;
              RestrictAddressFamilies = [
                "AF_UNIX"
                "AF_INET"
                "AF_INET6"
              ];
              SocketBindDeny = "any";
              SocketBindAllow = [
                "tcp:${toString port}"
                "tcp:${toString cfg.localMcpPort}"
              ];
              # Loopback (nginx + Libri core) and public HTTPS (Grok Bot webhook); LAN/tailnet shut.
              IPAddressAllow = fences.loopback;
              IPAddressDeny = fences.internetOnlyDeny;
            };
        };
      };
    };
}
