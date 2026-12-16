# ANTIGRAVITY HYGIENE
# Completed Antigravity CLI subagents leave behind per-conversation SQLite DBs
# and brain directories that Libri never resumes (transcripts are already in
# hippo2). Prune orphans older than 7 days weekly and keep Btrfs nodatacow (+C)
# on the hot SQLite/log directories to cut SSD write amplification.
{
  flake.nixosModules.seat =
    { lib, pkgs, ... }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.strings) escapeShellArg;
      inherit (lib.ship.topology) seat;

      prune = pkgs.writeShellApplication {
        name = "agy-prune";
        runtimeInputs = [
          pkgs.e2fsprogs
          pkgs.python3
        ];
        text = ''
          export SEAT_HOME=${escapeShellArg seat.home}
          export LIBRI_STATE_DB="/var/lib/libri-core/state.sqlite"
          exec python3 ${./agy-prune.py}
        '';
      };
    in
    {
      systemd.services.agy-prune = {
        description = "Prune orphaned Antigravity CLI conversation DBs and brain directories";
        serviceConfig = lib.ship.hardened.tenant // {
          Type = "oneshot";
          User = seat.user;
          Group = seat.user;
          ExecStart = lib.meta.getExe prune;
          ProtectHome = "read-only";
          ReadOnlyPaths = singleton "-/var/lib/libri-core";
          ReadWritePaths = singleton "-${seat.home}/.gemini/antigravity-cli";
          PrivateNetwork = true;
          RestrictAddressFamilies = "none";
          Nice = 15;
          IOSchedulingClass = "idle";
        };
      };

      systemd.timers.agy-prune = {
        wantedBy = singleton "timers.target";
        timerConfig = {
          OnCalendar = "weekly";
          Persistent = true;
        };
      };
    };
}
