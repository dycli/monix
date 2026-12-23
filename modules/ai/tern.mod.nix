# Tern 1.0 (Stencil Labs, MIT): native Rust terminal workspace with a session
# daemon, remote hosts over Tailscale, and Android/macOS clients.
{ self, lib, ... }:
let
  inherit (lib.lists) singleton;
  inherit (lib.meta) getExe';

  version = "1.0.3";
  buildId = "20261223-151650-8055aad";

  mkTernLinux =
    pkgs:
    pkgs.stdenv.mkDerivation {
      pname = "tern";
      inherit version;
      src = pkgs.fetchurl {
        url = "https://dl.stencil.so/builds/tern/${buildId}/Tern-${version}-linux-x86_64.tar.gz";
        sha256 = "77304866b7adb9f7d01d32a61ab379934a70df38916190c36eefcf6e53a7049d";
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
        sha256 = "9fe30eae48c1f01ef3fb70dc329df1020190e96a793d051812b17a488b8e0200";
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
      defaultAccess = pkgs.writeText "tern-access.toml" ''
        tailscale = false

        [[allow]]
        method = "ssh-key"
        identity = "*"
        users = ["bridge", "${config.primaryUser}"]
      '';
      accessPath =
        if config.tern.accessFile != null then toString config.tern.accessFile else toString defaultAccess;
    in
    {
      imports = singleton self.nixosModules.tern-client;

      options.tern.accessFile = lib.options.mkOption {
        type = lib.types.nullOr lib.types.path;
        default = null;
        description = "Host path to Tern remote access.toml (decrypted via agenix when Tailscale identities are configured).";
      };

      config = {
        # Tern opens each session through PAM (account and session stages,
        # no password step), under the service name "tern".
        security.pam.services.tern = { };
        systemd.services.tern-remote = {
          description = "Tern remote sessions";
          wantedBy = singleton "multi-user.target";
          after = [
            "network-online.target"
            "tailscaled.service"
          ];
          wants = singleton "network-online.target";
          serviceConfig = {
            # Stage the access policy via LoadCredential instead of passing
            # `/run/agenix/tern-access` directly: `tern remote serve`
            # canonicalizes `--access` at startup (`/run/agenix.d/<N>/...`),
            # so agenix rotating generations on `switcharoo` otherwise deletes
            # the cached path and locks out all remote logins until restart.
            LoadCredential = singleton "access.toml:${accessPath}";
            ExecStart = "${getExe' tern "tern"} remote serve --listen 0.0.0.0:8376 --state-dir /var/lib/tern --access %d/access.toml";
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
    };
}
