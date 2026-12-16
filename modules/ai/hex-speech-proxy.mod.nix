# Narrow Unix-socket HTTP/1.1 proxy exposing only Hex's stateless STT routes
# to services in the `hex-speech` group, without exposing Hex's control,
# dictation history, or meeting endpoints.
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.hex-speech-proxy;
  flake.nixosModules.hex-speech-proxy =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe;
      inherit (lib.modules) mkIf;
      inherit (lib.options) mkEnableOption mkOption;
      inherit (lib.strings) readFile;
      inherit (lib) types;
      inherit (lib.ship) fences;

      cfg = config.services.hexSpeechProxy;
      proxy = pkgs.writers.writePython3Bin "hex-speech-proxy" {
        flakeIgnore = singleton "E501";
      } (readFile ./hex-speech-proxy.py);
      localApiJson = "${config.users.users.${cfg.user}.home}/.local/share/hex/local-api.json";
    in
    {
      options.services.hexSpeechProxy = {
        enable = mkEnableOption "narrow Unix-socket STT proxy to Hex's local API";

        user = mkOption {
          type = types.str;
          default = config.primaryUser;
          description = "Desktop user whose Hex local-api.json the proxy reads.";
        };

        group = mkOption {
          type = types.str;
          default = "hex-speech";
          description = "Unix group permitted to connect to the proxy socket.";
        };

        socketPath = mkOption {
          type = types.str;
          default = "/run/hex-speech/api.sock";
          readOnly = true;
          description = "Unix domain socket path served by hex-speech-proxy.";
        };
      };

      config = {
        users.groups.${cfg.group} = mkIf cfg.enable { };

        systemd.services.hex-speech-proxy = mkIf cfg.enable {
          description = "Narrow STT proxy to Hex's local API";
          wantedBy = singleton "multi-user.target";
          environment = {
            HEX_SPEECH_SOCKET = cfg.socketPath;
            HEX_LOCAL_API_JSON = localApiJson;
          };
          serviceConfig = lib.ship.hardened.tenant // {
            User = cfg.user;
            Group = cfg.group;
            # Real UID/GID required so members of `hex-speech` reach the 0660 socket.
            PrivateUsers = false;
            # Hex writes local-api.json under the desktop user's home after login.
            ProtectHome = "read-only";
            RuntimeDirectory = "hex-speech";
            RuntimeDirectoryMode = "0750";
            ExecStart = getExe proxy;
            RestrictAddressFamilies = [
              "AF_UNIX"
              "AF_INET"
            ];
            IPAddressAllow = fences.loopback;
            IPAddressDeny = "any";
            Restart = "always";
            RestartSec = 5;
          };
        };
      };
    };
}
