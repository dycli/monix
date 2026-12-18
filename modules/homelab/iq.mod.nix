# Private zero-knowledge psychometric & personality studio at https://iq.<domain>
# (tailnet only): Brysbaert-calibrated Verbal Synonyms CAT, procedural 3x3
# Progressive Matrices & chiral 3D Rotation, clinical WAIS-IV Digit Span &
# Symbol Search, canonical BFAS-100, CRT-7, AOT-13, and CHC g-weighted composite.
#
# Privacy: runs as dedicated `iq:iq` with 0700 /var/lib/iq (seat user is NOT in
# group `iq`), and all user results are encrypted client-side with AES-256-GCM.
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.iq;
  flake.nixosModules.iq =
    {
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) removeAttrs;
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe;
      inherit (lib.ship) fences;

      port = 8996;
      iqAssets = pkgs.runCommand "iq-assets" { } ''
        mkdir -p $out
        cp ${./iq/server.py} $out/server.py
        cp ${./iq/index.html} $out/index.html
        cp ${./iq/style.css} $out/style.css
        cp ${./iq/app.js} $out/app.js
        cp ${./iq/psychometrics.js} $out/psychometrics.js
        cp ${./iq/crypto.js} $out/crypto.js
        cp ${./iq/vocab_bank.json} $out/vocab_bank.json
        cp ${./iq/viqt_bank.json} $out/viqt_bank.json
        cp ${./iq/marsib_bank.json} $out/marsib_bank.json
        cp ${./iq/bfas_bank.json} $out/bfas_bank.json
        cp ${./iq/rationality_bank.json} $out/rationality_bank.json
        cp -r ${./iq/marsib} $out/marsib
      '';
      iqBin = pkgs.writeShellApplication {
        name = "iq-server";
        runtimeInputs = singleton pkgs.python3;
        text = ''
          exec python3 ${iqAssets}/server.py
        '';
      };
    in
    {
      shipProxy.routes.iq = {
        inherit port;
        proxyExtra = ''
          proxy_buffering off;
        '';
      };

      users.users.iq = {
        isSystemUser = true;
        group = "iq";
      };
      users.groups.iq = { };

      systemd.services.iq = {
        description = "Private psychometric & personality calibration studio (iq.su.is)";
        wantedBy = singleton "multi-user.target";
        after = singleton "network-online.target";
        wants = singleton "network-online.target";
        environment = {
          IQ_HOST = "127.0.0.1";
          IQ_PORT = toString port;
          IQ_DATA_DIR = "%S/iq";
        };
        serviceConfig =
          removeAttrs lib.ship.hardened.tenant [
            "PrivateUsers"
            "UMask"
          ]
          // {
            User = "iq";
            Group = "iq";
            StateDirectory = "iq";
            StateDirectoryMode = "0700";
            UMask = "0077";
            ExecStart = getExe iqBin;
            Restart = "on-failure";
            RestrictAddressFamilies = [
              "AF_INET"
              "AF_INET6"
            ];
            SocketBindDeny = "any";
            SocketBindAllow = singleton "tcp:${toString port}";
            IPAddressAllow = fences.loopback;
            IPAddressDeny = "any";
          };
      };
    };
}
