# Tern 1.0 (Stencil Labs, MIT): native Rust terminal workspace with a session
# daemon, remote hosts over Tailscale, and Android/macOS clients.
{ self, lib, ... }:
let
  inherit (lib.lists) singleton;
  inherit (lib.meta) getExe';

  version = "1.0.0";
  buildId = "20261220-103148-02e75c1";

  mkTernLinux =
    pkgs:
    pkgs.stdenv.mkDerivation {
      pname = "tern";
      inherit version;
      src = pkgs.fetchurl {
        url = "https://dl.stencil.so/builds/tern/${buildId}/Tern-${version}-linux-x86_64.tar.gz";
        sha256 = "d939da715c2c45a9597a7b454c96576b98961cf389f4c9cb4d1540fcbaab9443";
      };
      sourceRoot = "tern";
      nativeBuildInputs = [
        pkgs.autoPatchelfHook
        pkgs.makeWrapper
      ];
      buildInputs = singleton pkgs.stdenv.cc.cc.lib;
      # The window, audio, browser blocks (WebKitGTK 4.1), and remote logins
      # (libpam) load libraries by name at run time (dlopen), which
      # autoPatchelf cannot see; runtimeDependencies puts them on the
      # binary's search path.
      runtimeDependencies = [
        pkgs.alsa-lib
        pkgs.cairo
        pkgs.glib
        pkgs.gtk3
        pkgs.libglvnd
        pkgs.libpulseaudio
        pkgs.libxkbcommon
        pkgs.linux-pam
        pkgs.vulkan-loader
        pkgs.wayland
        pkgs.webkitgtk_4_1
      ];
      installPhase = ''
        install -Dm755 tern $out/bin/tern
        wrapProgram $out/bin/tern \
          --prefix GIO_EXTRA_MODULES : "${pkgs.glib-networking}/lib/gio/modules"
      '';
      meta.license = lib.licenses.mit;
    };

  mkTernDarwin =
    pkgs:
    pkgs.stdenvNoCC.mkDerivation {
      pname = "tern";
      inherit version;
      src = pkgs.fetchurl {
        url = "https://dl.stencil.so/builds/tern/${buildId}/Tern-${version}-macos-arm64.dmg";
        sha256 = "0gnic22cvdh7mr1jwg2zf05gj23y0ncg0rxbjp8mgh92zfv7kdpx";
      };
      sourceRoot = ".";
      nativeBuildInputs = singleton pkgs.undmg;
      installPhase = ''
        app=$(find . -maxdepth 2 -name 'Tern.app' -type d | head -n 1)
        mkdir -p $out/Applications $out/bin
        cp -R "$app" $out/Applications/Tern.app
        ln -s "$out/Applications/Tern.app/Contents/MacOS/tern" $out/bin/tern
      '';
      meta.license = lib.licenses.mit;
    };
in
{
  flake.nixosModules.desktop = self.nixosModules.tern-client;
  flake.nixosModules.tern-client =
    { pkgs, ... }:
    let
      tern = mkTernLinux pkgs;
    in
    {
      environment.systemPackages = [
        tern
        # The tarball ships no icon or desktop file.
        (pkgs.makeDesktopItem {
          name = "tern";
          desktopName = "Tern";
          comment = "Terminal workspace";
          exec = "${getExe' tern "tern"} %U";
          icon = "utilities-terminal";
          categories = [
            "System"
            "TerminalEmulator"
          ];
        })
      ];
    };

  flake.darwinModules.desktop = self.darwinModules.tern-darwin;
  flake.darwinModules.tern-darwin =
    { config, pkgs, ... }:
    {
      home-manager.users.${config.primaryUser}.home.packages = singleton (mkTernDarwin pkgs);
    };

  flake.nixosModules.lab = self.nixosModules.tern-remote;
  flake.nixosModules.tern-remote =
    { config, pkgs, ... }:
    let
      tern = mkTernLinux pkgs;
    in
    {
      imports = singleton self.nixosModules.tern-client;

      # System remote service (root, logins through PAM) lets a tailnet login
      # or authorized SSH key open sessions as either bridge or the primary
      # user without passwords on Tern's default UDP port (8376) so tailnet
      # discovery and portless hostnames work out of the box.
      # tailscale = true is safe here: tailscale0 is the only interface the
      # firewall trusts, so only tailscaled delivers tailnet addresses.
      environment.etc."tern/access.toml".text = ''
        tailscale = true

        [[allow]]
        method = "tailscale"
        identity = "owner@tailnet.example"
        users = ["bridge", "${config.primaryUser}"]

        # The phone's replies outgrow the 1280-byte tailnet MTU before the
        # tailnet check runs, so it signs in with a key in authorized_keys instead.
        [[allow]]
        method = "ssh-key"
        identity = "*"
        users = ["bridge", "${config.primaryUser}"]
      '';
      # Tern opens each session through PAM (account and session stages,
      # no password step), under the service name "tern".
      security.pam.services.tern = { };
      systemd.services.tern-remote = {
        # Tern reads access.toml only at start.
        restartTriggers = singleton config.environment.etc."tern/access.toml".source;
        description = "Tern remote sessions";
        wantedBy = singleton "multi-user.target";
        after = [
          "network-online.target"
          "tailscaled.service"
        ];
        wants = singleton "network-online.target";
        serviceConfig = {
          ExecStart = "${getExe' tern "tern"} remote serve --listen 0.0.0.0:8376 --state-dir /var/lib/tern --access /etc/tern/access.toml";
          StateDirectory = "tern";
          StateDirectoryMode = "0700";
          Restart = "on-failure";
        };
      };

      # Start bridge's Tern session daemon automatically at boot so Tern host
      # plugins (e.g. `tern-jobs` scheduled agent jobs) run 24/7 across reboots
      # even before any desktop attaches. If a daemon is already listening on
      # the socket (e.g. during switcharoo), `tern daemon` exits 0 cleanly
      # without disturbing live panes.
      systemd.services.tern-daemon-bridge = {
        description = "Boot-persistent Tern session daemon for bridge";
        wantedBy = singleton "multi-user.target";
        after = [
          "network-online.target"
          "tern-remote.service"
        ];
        wants = singleton "network-online.target";
        restartIfChanged = false;
        stopIfChanged = false;
        serviceConfig = {
          Type = "simple";
          User = "bridge";
          Group = "bridge";
          WorkingDirectory = "/home/bridge";
          Environment = [
            "HOME=/home/bridge"
            "PATH=/etc/profiles/per-user/bridge/bin:/home/bridge/.local/state/tern/remote-bin:/run/current-system/sw/bin"
          ];
          ExecStart = "${getExe' tern "tern"} daemon --socket /home/bridge/.config/tern/daemon.sock";
          Restart = "on-failure";
          RestartSec = "5s";
        };
      };
    };
}
