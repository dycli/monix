# Tailnet-only agent canvas (`canvi.su.is`): agents publish versioned HTML
# pages, design artboards, slides, docs, formula sheets, and whiteboards;
# browser comments ("Send to agent") and the Chat rail route directly back
# into Libri core sessions via a lightweight `CANVI_T3` shim.
{ self, ... }:
{
  flake.nixosModules.lab = self.nixosModules.canvi;
  flake.nixosModules.canvi =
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
      inherit (lib.ship) fences;
      inherit (lib.ship.topology) seat;

      port = 8997;
      publicUrl = "https://canvi.${config.shipProxy.domain}";

      canviSrc = pkgs.fetchFromGitHub {
        owner = "sybil-solutions";
        repo = "canvi";
        rev = "d60390e5ec738a1cc60ec40be32b0fd74fb921e4";
        hash = "sha256-q9AATK2mjtn/B0OwhhMIlGExOZF9VCZpjZdGb0tYpug=";
      };

      canviRaw = pkgs.buildGoModule {
        pname = "canvi";
        version = "0-unstable-2026-12-19";
        src = canviSrc;
        sourceRoot = "${canviSrc.name}/canvi";
        vendorHash = null;
        doCheck = false;
        meta.mainProgram = "canvi";
      };

      # Bridges Canvi's `t3 thread show/send/start` calls to Libri core sessions
      # so browser comments and chat prompts land directly in Libri turns.
      canviLibriShim = pkgs.writers.writePython3Bin "canvi-libri-shim" { } ''
        import json
        import os
        import shutil
        import subprocess
        import sys


        def libri_bin() -> str:
            override = os.environ.get("CANVI_LIBRI_BIN")
            if override and os.path.exists(override):
                return override
            for candidate in (
                "/var/lib/libri-build/libri/bin/libri-core",
                shutil.which("libri-core"),
                shutil.which("libri"),
            ):
                if candidate and os.path.exists(candidate):
                    return candidate
            sys.stderr.write("canvi-libri-shim: libri-core binary not found\n")
            sys.exit(1)


        def run_libri(args: list[str]) -> subprocess.CompletedProcess[str]:
            env = dict(os.environ)
            env.setdefault("LIBRI_RUNTIME_DIR", "/run/libri-core")
            env.setdefault("LIBRI_DATA_DIR", "/var/lib/libri-core")
            return subprocess.run(
                [libri_bin(), *args],
                text=True,
                capture_output=True,
                env=env,
            )


        def read_prompt(arg: str) -> str:
            if arg == "-":
                return sys.stdin.read()
            return arg


        def handle_show(rest: list[str]) -> int:
            session_id = rest[0] if rest else ""
            if not session_id:
                sys.stderr.write("missing session id\n")
                return 2
            res = run_libri(["session", "show", "--json", session_id])
            if res.returncode != 0:
                sys.stderr.write(res.stderr or res.stdout)
                return res.returncode
            data = {}
            for line in res.stdout.splitlines():
                line = line.strip()
                if line:
                    try:
                        data = json.loads(line)
                        break
                    except json.JSONDecodeError:
                        pass
            out = {
                "thread": {
                    "projectId": data.get("cwd") or "",
                    "providerInstanceId": data.get("harness") or "",
                    "model": data.get("model") or "",
                }
            }
            print(json.dumps(out))
            return 0


        def handle_send(rest: list[str]) -> int:
            if len(rest) < 2:
                sys.stderr.write("usage: thread send <session> <prompt|->\n")
                return 2
            session_id = rest[0]
            prompt = read_prompt(" ".join(rest[1:]))
            res = run_libri(["send", session_id, "--", prompt])
            if res.stdout:
                sys.stdout.write(res.stdout)
            if res.stderr:
                sys.stderr.write(res.stderr)
            return res.returncode


        def handle_start(rest: list[str]) -> int:
            title = ""
            provider = ""
            model = ""
            positional: list[str] = []
            i = 0
            while i < len(rest):
                tok = rest[i]
                if tok == "--json":
                    i += 1
                elif tok == "--title" and i + 1 < len(rest):
                    title = rest[i + 1]
                    i += 2
                elif tok == "--provider" and i + 1 < len(rest):
                    provider = rest[i + 1]
                    i += 2
                elif tok == "--model" and i + 1 < len(rest):
                    model = rest[i + 1]
                    i += 2
                else:
                    positional.append(tok)
                    i += 1
            if len(positional) < 2:
                sys.stderr.write("usage: thread start ... <project> <prompt|->\n")
                return 2
            cwd = positional[0]
            prompt = read_prompt(" ".join(positional[1:]))
            harness = provider or os.environ.get("CANVI_LIBRI_HARNESS", "claude")
            cmd = ["session", "start", "--json", "--harness", harness]
            if model:
                cmd.extend(["--model", model])
            if cwd and os.path.isdir(cwd):
                cmd.extend(["--cwd", cwd])
            if title:
                cmd.extend(["--label", f"title={title}"])
            cmd.extend(["--", prompt])
            res = run_libri(cmd)
            if res.returncode != 0:
                sys.stderr.write(res.stderr or res.stdout)
                return res.returncode
            session_id = ""
            for line in res.stdout.splitlines():
                line = line.strip()
                if not line:
                    continue
                try:
                    obj = json.loads(line)
                    if isinstance(obj, dict) and obj.get("id"):
                        session_id = str(obj["id"])
                        break
                except json.JSONDecodeError:
                    pass
            if not session_id:
                msg = f"canvi-libri-shim: no session id: {res.stdout}\n"
                sys.stderr.write(msg)
                return 1
            print(json.dumps({"threadId": session_id}))
            return 0


        def main() -> int:
            args = sys.argv[1:]
            if len(args) >= 2 and args[0] == "thread":
                sub = args[1]
                rest = args[2:]
                if sub == "show":
                    return handle_show(rest)
                if sub == "send":
                    return handle_send(rest)
                if sub == "start":
                    return handle_start(rest)
            sys.stderr.write(f"canvi-libri-shim: unsupported arguments: {args!r}\n")
            return 2


        raise SystemExit(main())
      '';

      canviWrapped = pkgs.writeShellApplication {
        name = "canvi";
        text = ''
          export CANVI_URL="''${CANVI_URL:-${publicUrl}}"
          export CANVI_T3="''${CANVI_T3:-${getExe canviLibriShim}}"
          if [ -z "''${T3CODE_THREAD_ID:-}" ] && [ -n "''${LIBRI_SESSION:-}" ]; then
            export T3CODE_THREAD_ID="$LIBRI_SESSION"
          fi
          exec ${getExe canviRaw} "$@"
        '';
      };
    in
    {
      environment.systemPackages = singleton canviWrapped;

      environment.etc."libri-core/skills/canvi/SKILL.md".source =
        "${canviSrc}/canvi/skills/canvi/SKILL.md";

      services.tailscaleAuth = {
        enable = true;
        group = "nginx";
      };

      shipProxy.routes.canvi = {
        inherit port;
        proxyExtra = ''
          auth_request /_tailscale_auth;
          auth_request_set $ts_user $upstream_http_tailscale_user;
          auth_request_set $ts_name $upstream_http_tailscale_name;
          proxy_set_header Tailscale-User-Login $ts_user;
          proxy_set_header Tailscale-User-Name $ts_name;
          client_max_body_size 0;
          proxy_buffering off;
          proxy_request_buffering off;
          proxy_read_timeout 3600s;
        '';
      };

      services.nginx.virtualHosts."canvi.${config.shipProxy.domain}".locations."= /_tailscale_auth" = {
        extraConfig = ''
          internal;
          proxy_pass http://unix:${config.services.tailscaleAuth.socketPath}:/auth;
          proxy_pass_request_body off;
          proxy_set_header Content-Length "";
          proxy_set_header Host $host;
          proxy_set_header Remote-Addr $remote_addr;
          proxy_set_header Remote-Port $remote_port;
          proxy_set_header Original-URI $request_uri;
        '';
      };

      users.users.canvi = {
        isSystemUser = true;
        group = "canvi";
      };
      users.groups.canvi = { };

      systemd.services.canvi = {
        description = "Canvi tailnet agent canvas server (canvi.su.is)";
        wantedBy = singleton "multi-user.target";
        after = singleton "network-online.target";
        wants = singleton "network-online.target";
        serviceConfig =
          removeAttrs lib.ship.hardened.tenant [
            "PrivateUsers"
            "UMask"
          ]
          // {
            User = "canvi";
            Group = "canvi";
            StateDirectory = "canvi";
            StateDirectoryMode = "0750";
            UMask = "0027";
            ExecStart = "${getExe canviRaw} serve --data /var/lib/canvi --addr 127.0.0.1:${toString port} --url ${publicUrl}";
            Restart = "on-failure";
            RestartSec = 2;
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

      # Delivers Canvi browser comments ("Send to agent") and Chat-rail prompts
      # directly into Water's Libri core sessions.
      systemd.services.canvi-node = {
        description = "Canvi node daemon routing comments and chat prompts into Libri sessions";
        wantedBy = singleton "multi-user.target";
        after = [
          "canvi.service"
          "nginx.service"
          "tailscale-nginx-auth.service"
          "network-online.target"
        ];
        wants = [
          "canvi.service"
          "network-online.target"
        ];
        environment = {
          CANVI_URL = publicUrl;
          CANVI_T3 = getExe canviLibriShim;
          CANVI_LIBRI_HARNESS = "claude";
          LIBRI_RUNTIME_DIR = "/run/libri-core";
          LIBRI_DATA_DIR = "/var/lib/libri-core";
        };
        serviceConfig = {
          User = seat.user;
          Group = seat.user;
          WorkingDirectory = seat.home;
          ExecStart = "${getExe canviRaw} node --project ${seat.home}";
          Restart = "on-failure";
          RestartSec = 5;
        };
      };
    };
}
