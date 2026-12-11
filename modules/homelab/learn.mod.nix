# Personal distraction-free learning studio at https://learn.<domain> (tailnet
# only): structured tracks/courses/items in SQLite (/var/lib/learn), sandboxed
# local code execution (OpenJDK 21, Python, Bash), live Libri Tutor session
# sync over client.sock, and a loopback MCP door (`mcpPort`) for Tutor agency.
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.learn;
  flake.nixosModules.learn =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) removeAttrs;
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe;
      inherit (lib.options) mkOption;
      inherit (lib) types;
      inherit (lib.ship) fences topology;

      cfg = config.learn;
      port = 8994;
      learn = lib.ship.rustTool pkgs { src = ./learn; };
    in
    {
      options.learn = {
        mcpPort = mkOption {
          type = types.port;
          default = 8995;
          readOnly = true;
          description = "Loopback port of the assistants' MCP door, at /mcp.";
        };
        tokenFile = mkOption {
          type = types.str;
          default = "/var/lib/learn/libri.token";
          readOnly = true;
          description = "Libri core credential minted by libri-bootstrap for live Tutor sync.";
        };
      };

      config = {
        shipProxy.routes.learn = {
          inherit port;
          proxyExtra = ''
            proxy_buffering off;
            proxy_read_timeout 3600s;
          '';
        };

        users.users.learn = {
          isSystemUser = true;
          group = "learn";
        };
        users.groups.learn.members = singleton topology.seat.user;

        systemd.services.learn = {
          description = "Personal learning studio and sandboxed code runner";
          wantedBy = singleton "multi-user.target";
          after = [
            "network-online.target"
            "libri-core.service"
          ];
          wants = singleton "network-online.target";
          path = [
            pkgs.jdk21_headless
            pkgs.python3
            pkgs.bash
            pkgs.coreutils
          ];
          environment = {
            LEARN_LISTEN = "127.0.0.1:${toString port}";
            LEARN_MCP_LISTEN = "127.0.0.1:${toString cfg.mcpPort}";
            LEARN_STATE = "%S/learn";
            LEARN_LIBRI_SOCKET = "/run/libri-core/client.sock";
            LEARN_LIBRI_TOKEN_FILE = cfg.tokenFile;
          };
          serviceConfig =
            removeAttrs lib.ship.hardened.tenant [
              "PrivateUsers"
              "UMask"
            ]
            // {
              User = "learn";
              Group = "learn";
              SupplementaryGroups = singleton "libri-clients";
              StateDirectory = "learn";
              StateDirectoryMode = "0750";
              UMask = "0027";
              ExecStart = getExe learn;
              Restart = "on-failure";
              RestrictAddressFamilies = [
                "AF_UNIX"
                "AF_INET"
                "AF_INET6"
              ];
              SocketBindDeny = "any";
              SocketBindAllow = [
                "tcp:${toString port}"
                "tcp:${toString cfg.mcpPort}"
              ];
              # Loopback only (nginx + MCP); compiled student code has zero egress.
              IPAddressAllow = fences.loopback;
              IPAddressDeny = "any";
            };
        };
      };
    };
}
