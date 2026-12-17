# usage: every subscription's limits (Claude, ChatGPT/Codex, OpenCode Go),
# read live from each provider on each connection to /run/usage.sock and
# never stored. The seat's `usage` and the household assistants' `usage`
# tool both read it; only this service sees the logins. Claude's usage
# endpoint takes only a full login, so it reads the seat's, which the seat
# keeps fresh, and never renews it; Codex runs on the household login
# (modules/ai/libri/) and renews that itself. Undocumented endpoints; expect
# them to change.
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.usage;
  flake.nixosModules.usage =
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
      inherit (lib.strings) readFile;
      inherit (lib.ship) fences;

      inherit (lib.ship.topology) seat;

      report = pkgs.writers.writePython3Bin "usage-report" {
        flakeIgnore = singleton "E501";
      } (readFile ./usage.py);

      share = pkgs.writers.writePython3Bin "usage-share" {
        flakeIgnore = singleton "E501";
      } (readFile ./usage-share.py);
    in
    {
      users.groups.usage = { };
      users.users.${seat.user}.extraGroups = singleton "usage";
      users.users.yeoman-image.extraGroups = singleton "usage";

      systemd.sockets.usage = {
        description = "Subscription limits";
        wantedBy = singleton "sockets.target";
        socketConfig = {
          ListenStream = "/run/usage.sock";
          Accept = true;
          MaxConnections = 4;
          SocketMode = "0660";
          SocketGroup = "usage";
        };
      };

      # Who used them: the seat's transcripts and every assistant's journal
      # lines, read as the seat, offline.
      systemd.sockets.usage-share = {
        description = "Subscription use per assistant";
        wantedBy = singleton "sockets.target";
        socketConfig = {
          ListenStream = "/run/usage-share.sock";
          Accept = true;
          MaxConnections = 2;
          SocketMode = "0660";
          SocketGroup = "usage";
        };
      };

      systemd.services."usage-share@" = {
        description = "One subscription-use split";
        path = singleton pkgs.systemd;
        environment = {
          SEAT_HOME = seat.home;
          SEAT_NAME = "bridge";
        };
        serviceConfig = removeAttrs lib.ship.hardened.tenant (singleton "PrivateUsers") // {
          User = seat.user;
          # Reads the journal through the seat's systemd-journal group.
          ProtectHome = "read-only";
          PrivateNetwork = true;
          RestrictAddressFamilies = singleton "AF_UNIX";
          ExecStart = getExe share;
          StandardInput = "socket";
          StandardOutput = "socket";
          StandardError = "journal";
        };
      };

      systemd.services."usage@" = {
        description = "One subscription-limits report";
        path = singleton pkgs.codex;
        environment = {
          HOME = "/var/lib/yeoman-image";
          CODEX_HOME = "/var/lib/yeoman-image";
          USAGE_SHARE = "/run/usage-share.sock";
        };
        serviceConfig = lib.ship.hardened.tenant // {
          User = "yeoman-image";
          Group = "yeoman-image";
          StateDirectory = "yeoman-image";
          StateDirectoryMode = "0700";
          LoadCredential = [
            "claude:${seat.home}/.claude/.credentials.json"
            "opencode:${config.secrets.opencode-key.path}"
            "commandcode:${config.secrets.commandcode-key.path}"
            "mistral:${config.secrets.mistral-key.path}"
          ];
          ExecStart = getExe report;
          # AF_UNIX reaches usage-share.
          RestrictAddressFamilies = [
            "AF_UNIX"
            "AF_INET"
            "AF_INET6"
          ];
          StandardInput = "socket";
          StandardOutput = "socket";
          StandardError = "journal";
          IPAddressAllow = fences.loopback;
          IPAddressDeny = fences.internetOnlyDeny ++ singleton "127.0.0.0/8";
          # Hides the seat's Codex config and its MCP servers.
          BindReadOnlyPaths = singleton "${pkgs.emptyDirectory}:/etc/codex";
        };
      };
    };
}
