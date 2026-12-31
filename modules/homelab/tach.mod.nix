# Fleet compute telemetry, uptime monitor, and long-term peak tracker (`tach`).
#
# - `tach agent` runs on every host (Linux + macOS), fenced to loopback + tailnet.
# - `tach hub` runs on BOTH `water` (`https://status.su.is` + local `ntfy` alerts)
#   and `air` (cloud buddy hub / off-site replica that stays up during home outages).
{ self, ... }:
let
  mkTach =
    pkgs:
    pkgs.rustPlatform.buildRustPackage {
      pname = "tach";
      version = "0.1.0";
      src = ./tach;
      cargoLock.lockFile = ./tach/Cargo.lock;
      nativeBuildInputs = [ pkgs.pkg-config ];
      buildInputs = [ pkgs.sqlite ];
      meta.mainProgram = "tach";
    };

  agentPort = 9199;
  hubPort = 9190;

  fleetTargets = [
    "water=http://100.102.113.74:${toString agentPort}"
    "air=http://100.107.48.89:${toString agentPort}"
    "earth=http://100.100.89.17:${toString agentPort}"
    "fire=http://100.110.237.123:${toString agentPort}"
    "metal=http://100.118.114.0:${toString agentPort}"
  ];

  mkHubService =
    {
      lib,
      pkgs,
      ntfyUrl ? null,
    }:
    let
      inherit (lib.lists) optional singleton;
      inherit (lib.meta) getExe;
      inherit (lib.ship) fences;
      tach = mkTach pkgs;
      targetFlags = lib.strings.concatMapStringsSep " " (t: "--target ${t}") fleetTargets;
      ntfyFlag = lib.strings.optionalString (ntfyUrl != null) " --ntfy ${ntfyUrl}";
    in
    {
      description = "Tach fleet telemetry & uptime hub";
      wantedBy = singleton "multi-user.target";
      after = [
        "network-online.target"
        "tailscaled.service"
        "tach-agent.service"
      ];
      wants = singleton "network-online.target";
      serviceConfig = {
        DynamicUser = true;
        StateDirectory = "tach";
        ExecStart = "${getExe tach} hub --bind 127.0.0.1:${toString hubPort} --db /var/lib/tach/tach.db --interval 15 ${targetFlags}${ntfyFlag}";
        Restart = "always";
        RestartSec = "5s";
        IPAddressAllow = fences.loopback ++ singleton fences.tailnet;
        IPAddressDeny = "any";
        NoNewPrivileges = true;
        PrivateTmp = true;
        ProtectSystem = "strict";
        ProtectHome = true;
      };
    };
in
{
  # Every Linux host runs `tach agent` (loopback + tailnet only) and gets the `tach` CLI.
  flake.nixosModules.default = self.nixosModules.tach-agent;
  flake.nixosModules.tach-agent =
    { lib, pkgs, ... }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe;
      inherit (lib.ship) fences;
      tach = mkTach pkgs;
    in
    {
      environment.systemPackages = singleton tach;

      systemd.services.tach-agent = {
        description = "Tach local compute telemetry agent";
        wantedBy = singleton "multi-user.target";
        after = [
          "network-online.target"
          "tailscaled.service"
        ];
        wants = singleton "network-online.target";
        path = [
          pkgs.coreutils
          pkgs.procps
        ];
        serviceConfig = {
          DynamicUser = true;
          ExecStart = "${getExe tach} agent --bind 0.0.0.0:${toString agentPort} --interval 15";
          Restart = "always";
          RestartSec = "5s";
          IPAddressAllow = fences.loopback ++ singleton fences.tailnet;
          IPAddressDeny = "any";
          NoNewPrivileges = true;
          PrivateTmp = true;
          ProtectSystem = "strict";
          ProtectHome = true;
        };
      };
    };

  # Primary hub on Water (lab): served at https://status.su.is + pushes alerts to Water's ntfy.
  flake.nixosModules.lab = self.nixosModules.tach-hub;
  flake.nixosModules.tach-hub =
    { lib, pkgs, ... }:
    {
      shipProxy.routes.status = {
        port = hubPort;
      };

      systemd.services.tach-hub = mkHubService {
        inherit lib pkgs;
        ntfyUrl = "http://127.0.0.1:8991/alerts";
      };
    };

  # Cloud buddy hub on Air (web): off-site replica & outage-proof watcher for Water.
  flake.nixosModules.web = self.nixosModules.tach-buddy;
  flake.nixosModules.tach-buddy =
    { lib, pkgs, ... }:
    {
      systemd.services.tach-hub = mkHubService {
        inherit lib pkgs;
      };
    };

  # macOS agent (`metal`).
  flake.darwinModules.default = self.darwinModules.tach-agent;
  flake.darwinModules.tach-agent =
    { lib, pkgs, ... }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe;
      tach = mkTach pkgs;
    in
    {
      environment.systemPackages = singleton tach;
      launchd.daemons.tach-agent = {
        serviceConfig = {
          ProgramArguments = [
            (getExe tach)
            "agent"
            "--bind"
            "0.0.0.0:${toString agentPort}"
            "--interval"
            "15"
          ];
          RunAtLoad = true;
          KeepAlive = true;
        };
      };
    };
}
