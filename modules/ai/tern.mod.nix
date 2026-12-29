# Tern 1.0 (Stencil Labs, MIT): native Rust terminal workspace with a session
# daemon, remote hosts over Tailscale, and Android/macOS clients.
{ self, lib, ... }:
let
  inherit (lib.lists) elem filter singleton;
  inherit (lib.meta) getExe';

  version = "1.0.3";
  buildId = "20261223-151650-8055aad";

  # WPE WebKit 2.54.3 (matching nixpkgs' webkitgtk_6_0 2.54.3): Tern's primary
  # Linux browser backend. Streams live DMA-BUF/SHM frames with audio & video
  # directly into Tern's GPU renderer instead of falling back to WebKitGTK's
  # offscreen snapshot window.
  mkWpeWebKit =
    pkgs:
    pkgs.webkitgtk_6_0.overrideAttrs (old: {
      pname = "wpewebkit";
      version = "2.54.3";
      name = "wpewebkit-2.54.3";
      outputs = [
        "out"
        "dev"
      ];
      separateDebugInfo = false;
      src = pkgs.fetchurl {
        url = "https://wpewebkit.org/releases/wpewebkit-2.54.3.tar.xz";
        sha256 = "1r55m1zj7mr1anva1azbm5sfhqm48h7kjr8lc9hw1si3mqrgsykq";
      };
      nativeBuildInputs = filter (
        p:
        !(elem (p.pname or "") [
          "gi-docgen"
          "gobject-introspection"
        ])
      ) old.nativeBuildInputs;
      buildInputs = old.buildInputs ++ [
        pkgs.cairo
        pkgs.fontconfig
        pkgs.libdrm
        pkgs.libinput
        pkgs.libjpeg
        pkgs.libpng
        pkgs.libwpe
        pkgs.libwpe-fdo
        pkgs.woff2
        pkgs.zlib
      ];
      propagatedBuildInputs = [
        pkgs.libsoup_3
        pkgs.libwpe
        pkgs.libwpe-fdo
      ];
      cmakeFlags = [
        "-DPORT=WPE"
        "-DENABLE_WPE_PLATFORM=ON"
        "-DENABLE_WPE_PLATFORM_HEADLESS=ON"
        "-DENABLE_WPE_PLATFORM_DRM=ON"
        "-DENABLE_WPE_PLATFORM_WAYLAND=ON"
        "-DENABLE_DOCUMENTATION=OFF"
        "-DENABLE_INTROSPECTION=OFF"
        "-DENABLE_MINIBROWSER=OFF"
        "-DENABLE_GAMEPAD=OFF"
        "-DENABLE_BUBBLEWRAP_SANDBOX=ON"
        "-DBWRAP_EXECUTABLE=${lib.getExe pkgs.bubblewrap}"
        "-DDBUS_PROXY_EXECUTABLE=${lib.getExe pkgs.xdg-dbus-proxy}"
        "-DUSE_LIBSECRET=ON"
      ];
      postFixup = "";
    });

  mkTernLinux =
    pkgs:
    let
      wpewebkit = mkWpeWebKit pkgs;
      gstPlugins = pkgs.lib.makeSearchPathOutput "lib" "lib/gstreamer-1.0" [
        pkgs.gst_all_1.gst-plugins-base
        pkgs.gst_all_1.gst-plugins-good
        pkgs.gst_all_1.gst-plugins-bad
        pkgs.gst_all_1.gst-libav
      ];
    in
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
      # The window, audio, browser blocks (WPE WebKit 2.0 + WPEBackend-fdo,
      # with WebKitGTK 4.1 fallback), and remote logins (libpam) load libraries
      # by name at run time (dlopen), which autoPatchelf cannot see;
      # runtimeDependencies puts them on `.tern-wrapped`'s DT_RUNPATH without
      # leaking LD_LIBRARY_PATH into child shells.
      runtimeDependencies = [
        pkgs.alsa-lib
        pkgs.cairo
        pkgs.glib
        pkgs.gst_all_1.gstreamer
        pkgs.gst_all_1.gst-plugins-base
        pkgs.gtk3
        pkgs.libdrm
        pkgs.libepoxy
        pkgs.libgbm
        pkgs.libglvnd
        pkgs.libpulseaudio
        pkgs.libwpe
        pkgs.libwpe-fdo
        pkgs.libxkbcommon
        pkgs.linux-pam
        pkgs.vulkan-loader
        pkgs.wayland
        pkgs.webkitgtk_4_1
        wpewebkit
      ];
      installPhase = ''
        install -Dm755 tern $out/bin/tern
        wrapProgram $out/bin/tern \
          --prefix GIO_EXTRA_MODULES : "${pkgs.glib-networking}/lib/gio/modules" \
          --prefix GST_PLUGIN_SYSTEM_PATH_1_0 : "${gstPlugins}"
      '';
      meta.license = lib.licenses.mit;
    };

  # Keep settings.json writable for Tern's GUI Preferences while ensuring
  # clicked web/GitHub links open in the system default browser (Helium).
  mkTernSettingsActivation =
    pkgs:
    let
      jq = lib.getExe pkgs.jq;
    in
    ''
      ternSettings="$HOME/.config/tern/settings.json"
      current=$(cat "$ternSettings" 2>/dev/null || printf '{}')
      if ! printf '%s' "$current" | ${jq} -e '.link_target == "Browser" and .github_links == false' >/dev/null 2>&1; then
        next=$(printf '%s' "$current" | ${jq} '.link_target = "Browser" | .github_links = false') || exit 1
        if [[ -v DRY_RUN ]]; then
          echo "would update $ternSettings"
        else
          mkdir -p "$(dirname "$ternSettings")"
          (umask 077 && printf '%s\n' "$next" > "$ternSettings.tmp")
          if [ -e "$ternSettings" ]; then chmod --reference="$ternSettings" "$ternSettings.tmp"; fi
          mv "$ternSettings.tmp" "$ternSettings"
        fi
      fi
    '';

  # Keep ~/.omp/agent/config.yml writable for `omp /model` while ensuring
  # `modelRoles.smol` (also Carly's default `@smol`) uses Stencil DeepSeek Flash.
  mkOmpSmolActivation =
    pkgs:
    let
      py = lib.getExe pkgs.python3;
    in
    ''
      ompConfig="$HOME/.omp/agent/config.yml"
      if [[ -v DRY_RUN ]]; then
        echo "would ensure modelRoles.smol in $ompConfig"
      else
        ${py} - "$ompConfig" <<'PY'
import os, re, sys

path = sys.argv[1]
target = "stencil/deepseek/deepseek-v4.1-flash"
text = open(path, "r", encoding="utf-8").read() if os.path.exists(path) else ""
lines = text.splitlines(keepends=True)

role_idx = next((i for i, l in enumerate(lines) if re.match(r"^modelRoles:\s*(\{\}\s*)?$", l)), None)
if role_idx is None:
    if lines and not lines[-1].endswith("\n"):
        lines[-1] += "\n"
    lines.extend(["modelRoles:\n", f"  smol: {target}\n"])
else:
    lines[role_idx] = "modelRoles:\n"
    end = role_idx + 1
    while end < len(lines) and (lines[end].startswith((" ", "\t")) or lines[end].strip() == ""):
        end += 1
    smol_idx = next(
        (i for i in range(role_idx + 1, end) if re.match(r"^[ \t]+smol:\s*", lines[i])),
        None,
    )
    if smol_idx is not None:
        indent = re.match(r"^([ \t]+)", lines[smol_idx]).group(1)
        new_line = f"{indent}smol: {target}\n"
        if lines[smol_idx] == new_line:
            sys.exit(0)
        lines[smol_idx] = new_line
    else:
        lines.insert(role_idx + 1, f"  smol: {target}\n")

os.makedirs(os.path.dirname(path), exist_ok=True)
tmp = path + ".tmp"
fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
with os.fdopen(fd, "w", encoding="utf-8") as f:
    f.writelines(lines)
os.replace(tmp, path)
PY
      fi
    '';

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
  flake.homeModules.cockpit =
    { lib, pkgs, ... }:
    {
      home.activation.ternLinkDefaults = lib.hm.dag.entryAfter (singleton "writeBoundary") (
        mkTernSettingsActivation pkgs
      );
      home.activation.ompSmolDefault = lib.hm.dag.entryAfter (singleton "writeBoundary") (
        mkOmpSmolActivation pkgs
      );
    };

  flake.nixosModules.desktop = self.nixosModules.tern-client;
  flake.nixosModules.tern-client =
    { config, pkgs, ... }:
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

      home-manager.users.${config.primaryUser} =
        { lib, ... }:
        {
          home.activation.ternLinkDefaults = lib.hm.dag.entryAfter (singleton "writeBoundary") (
            mkTernSettingsActivation pkgs
          );
          home.activation.ompSmolDefault = lib.hm.dag.entryAfter (singleton "writeBoundary") (
            mkOmpSmolActivation pkgs
          );
        };
    };

  flake.darwinModules.desktop = self.darwinModules.tern-darwin;
  flake.darwinModules.tern-darwin =
    { config, pkgs, ... }:
    {
      home-manager.users.${config.primaryUser} =
        { lib, ... }:
        {
          home.packages = singleton (mkTernDarwin pkgs);
          home.activation.ompSmolDefault = lib.hm.dag.entryAfter (singleton "writeBoundary") (
            mkOmpSmolActivation pkgs
          );
        };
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
