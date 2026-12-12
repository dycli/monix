# The seat's graphical session: a headless sway under the seat's own systemd
# user manager, so what its agents launch (browsers, desktop apps under test)
# gets a real Wayland display, session bus and portals instead of each tool
# starting its own. Sway rather than Hyprland because Hyprland needs a DRM
# seat to start; wlroots runs on its headless backend alone.
#
# The captain watches it over VNC on Water's tailnet address. wayvnc serves
# only a UNIX socket in the seat's runtime directory; a system socket outside
# the seat's slice carries the tailnet side, so the seat's address fence
# stays shut. Tailnet membership is the gate, as for every service here.
_:
let
  # libwayland's first automatic socket name; the session is the only
  # compositor in the seat's runtime directory.
  display = "wayland-1";
  swaySocket = "sway-ipc.sock";
  vncSocket = "wayvnc.sock";
in
{
  flake.homeModules.cockpit =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe getExe';
    in
    {
      wayland.windowManager.sway = {
        enable = true;
        # Starts sway-session.target with the display in the user manager's
        # environment once the compositor is up.
        systemd.enable = true;
        config = {
          # Taller 4:3 default shows more vertical content per screenshot and
          # fits both split Libri tiles and portrait phones; resizes live via
          # `swaymsg output HEADLESS-1 mode WxH@60Hz`.
          output.HEADLESS-1.resolution = "1440x1080@60Hz";
          workspaceLayout = "tabbed";
          window = {
            border = 1;
            titlebar = false;
          };
          bars = [ ];
          # Stable symlink so long-lived system services and agent shells keep
          # reaching sway IPC across compositor restarts.
          startup = singleton {
            command = "${getExe' pkgs.coreutils "ln"} -sfn \"$SWAYSOCK\" \"$XDG_RUNTIME_DIR/${swaySocket}\"";
            always = true;
          };
        };
      };

      # Route portals on the headless sway seat to wlr + gtk rather than
      # inheriting the host's Hyprland portal backend.
      xdg.configFile."xdg-desktop-portal/sway-portals.conf".text = ''
        [preferred]
        default=gtk
        org.freedesktop.impl.portal.Screencast=wlr
        org.freedesktop.impl.portal.Screenshot=wlr
      '';

      systemd.user.services.sway = {
        Unit.Description = "The seat's headless Wayland session";
        Service = {
          ExecStart = getExe config.wayland.windowManager.sway.package;
          # Drawn on the GPU: under wlroots' software renderer a Vulkan
          # client such as vkcube crashes on its first frame.
          Environment = [
            "WLR_BACKENDS=headless"
            "WLR_LIBINPUT_NO_DEVICES=1"
            "WLR_RENDERER=gles2"
            "WLR_RENDER_DRM_DEVICE=/dev/dri/renderD128"
          ];
          Restart = "on-failure";
        };
        Install.WantedBy = singleton "default.target";
      };

      dconf.settings."org/gnome/desktop/interface".toolkit-accessibility = true;

      systemd.user.services.at-spi-dbus-bus = {
        Unit = {
          Description = "AT-SPI2 accessibility bus for the seat's session";
          PartOf = singleton "sway-session.target";
          After = singleton "sway-session.target";
        };
        Service = {
          ExecStart = "${pkgs.at-spi2-core}/libexec/at-spi-bus-launcher --launch-immediately";
          Restart = "on-failure";
        };
        Install.WantedBy = singleton "sway-session.target";
      };

      systemd.user.services.wayvnc = {
        Unit = {
          Description = "VNC server for the seat's session";
          PartOf = singleton "sway-session.target";
          After = singleton "sway-session.target";
        };
        Service = {
          ExecStartPre = "${getExe' pkgs.coreutils "rm"} -f %t/${vncSocket}";
          ExecStart = "${getExe pkgs.wayvnc} --output=HEADLESS-1 --max-fps=60 --render-cursor --unix-socket %t/${vncSocket}";
          Restart = "on-failure";
        };
        Install.WantedBy = singleton "sway-session.target";
      };

      home.sessionVariables = {
        SWAYSOCK = "/run/user/${toString lib.ship.topology.seat.uid}/${swaySocket}";
        DISPLAY = ":0";
        ACCESSIBILITY_ENABLED = "1";
        GNOME_ACCESSIBILITY = "1";
        QT_LINUX_ACCESSIBILITY_ALWAYS_ON = "1";
      };

      home.packages = [
        pkgs.at-spi2-core
        pkgs.brave
        pkgs.firefox
        pkgs.grim
        pkgs.ladybird
        pkgs.wayvnc
        pkgs.wl-clipboard
        pkgs.wtype
      ];
    };

  flake.nixosModules.seat =
    {
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.modules) mkForce;
      inherit (lib.ship.topology) seat hostTailnetAddr;

      runtime = "/run/user/${toString seat.uid}";
      # ProtectHome=true also masks /run/user with an inaccessible dir, hiding
      # the seat's sway, wayland and wayvnc sockets under /run/user/<uid>.
      seatRuntimeAccess = {
        ProtectHome = mkForce false;
        InaccessiblePaths = [
          "/home"
          "/root"
        ];
        ReadWritePaths = singleton runtime;
      };
      # The seat's system services join the session rather than run beside it.
      session = {
        wants = singleton "user@${toString seat.uid}.service";
        after = singleton "user@${toString seat.uid}.service";
        environment = {
          XDG_RUNTIME_DIR = runtime;
          WAYLAND_DISPLAY = display;
          SWAYSOCK = "${runtime}/${swaySocket}";
          DISPLAY = ":0";
          DBUS_SESSION_BUS_ADDRESS = "unix:path=${runtime}/bus";
          ACCESSIBILITY_ENABLED = "1";
          GNOME_ACCESSIBILITY = "1";
          QT_LINUX_ACCESSIBILITY_ALWAYS_ON = "1";
        };
      };
    in
    {
      # The user manager, and with it the session, runs from boot.
      users.users.${seat.user}.linger = true;

      xdg.portal.extraPortals = singleton pkgs.xdg-desktop-portal-wlr;

      systemd.services = {
        libri-core = session;
        libri-addon-desktop = session // {
          serviceConfig = seatRuntimeAccess;
        };
        tern-remote = session;
        paseo = session;

        seat-vnc = {
          description = "VNC to the seat's session, on the tailnet";
          requires = singleton "seat-vnc.socket";
          after = singleton "seat-vnc.socket";
          serviceConfig = seatRuntimeAccess // {
            # The seat's own runtime directory is readable only by the seat.
            User = seat.user;
            ExecStart = "${pkgs.systemd}/lib/systemd/systemd-socket-proxyd /run/user/${toString seat.uid}/${vncSocket}";
            PrivateNetwork = true;
            NoNewPrivileges = true;
            ProtectSystem = "strict";
          };
        };

        seat-vnc-gateway = {
          description = "VNC socket proxy from the seat's session to libri-gateway";
          requires = singleton "seat-vnc-gateway.socket";
          after = singleton "seat-vnc-gateway.socket";
          serviceConfig = seatRuntimeAccess // {
            User = seat.user;
            ExecStart = "${pkgs.systemd}/lib/systemd/systemd-socket-proxyd /run/user/${toString seat.uid}/${vncSocket}";
            PrivateNetwork = true;
            NoNewPrivileges = true;
            ProtectSystem = "strict";
          };
        };
      };

      systemd.sockets = {
        seat-vnc = {
          description = "VNC to the seat's session, on the tailnet";
          wantedBy = singleton "sockets.target";
          socketConfig = {
            ListenStream = "${hostTailnetAddr}:5900";
            # Binds before tailscaled has brought the address up.
            FreeBind = true;
            IPAddressAllow = lib.ship.fences.tailnet;
            IPAddressDeny = "any";
          };
        };

        seat-vnc-gateway = {
          description = "Local VNC socket for libri-gateway's Desktop tile";
          wantedBy = singleton "sockets.target";
          socketConfig = {
            ListenStream = "/run/libri-desktop/vnc.sock";
            DirectoryMode = "0755";
            SocketMode = "0660";
            SocketUser = seat.user;
            SocketGroup = "libri-gateway";
          };
        };
      };
    };
}
