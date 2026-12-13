# Per-assistant lifecycle units: `<prefix>-bootstrap.service` (mints missing
# core credentials and ensures an open main session) and `<prefix>-ready.service`
# (proves core, served add-ons, gateway, A2A, and hippo2 answer).
{ inputs, ... }:
{
  flake.nixosModules.libri =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.attrsets) mapAttrsToList optionalAttrs;
      inherit (lib.lists) optionals singleton;
      inherit (lib.meta) getExe getExe';
      inherit (lib.modules) mkMerge;
      inherit (lib.strings) concatStringsSep escapeShellArg optionalString;

      common = import ./common.nix {
        inherit
          config
          inputs
          lib
          pkgs
          ;
      };
      inherit (common) assistantInfo core enabledAssistants;

      mkLifecycle =
        name: assistant:
        let
          info = assistantInfo assistant;
          inherit (info)
            a2aCfg
            a2aServe
            coreUnit
            gatewayUnit
            gw
            gwToken
            prefix
            servedAddons
            ;
        in
        {
          "${prefix}-ready" = {
            description =
              if prefix == "libri" then
                "Proves Bridge's Stage 2 Libri core, gateway and hippo2 answer"
              else
                "Proves ${name}'s Stage 2 Libri core, gateway and hippo2 answer";
            wantedBy = singleton "multi-user.target";
            after =
              singleton "${coreUnit}.service"
              ++ optionals (assistant.hippo2Unit != null) (singleton assistant.hippo2Unit)
              ++ optionals gw.enable (
                singleton "${gatewayUnit}.service" ++ map (n: "${prefix}-addon-${n}.service") servedAddons
              )
              ++ optionals a2aServe (singleton "${prefix}-addon-a2a.service");
            restartTriggers =
              singleton config.systemd.units."${coreUnit}.service".unit
              ++ optionals (assistant.hippo2Unit != null) (
                singleton config.systemd.units.${assistant.hippo2Unit}.unit
              )
              ++ optionals gw.enable (
                singleton config.systemd.units."${gatewayUnit}.service".unit
                ++ map (n: config.systemd.units."${prefix}-addon-${n}.service".unit) servedAddons
              )
              ++ optionals a2aServe (singleton config.systemd.units."${prefix}-addon-a2a.service".unit);
            path = [
              config.systemd.package
              pkgs.coreutils
              pkgs.curl
            ];
            serviceConfig = {
              Type = "oneshot";
              RemainAfterExit = true;
              User = assistant.user;
              TimeoutStartSec = 180;
            };
            script = ''
              for _ in $(seq 85); do
                curl -fsS -m3 --unix-socket ${assistant.socketPath} http://localhost/v1/host >/dev/null && break
                sleep 1
              done
              curl -fsS -m3 --unix-socket ${assistant.socketPath} http://localhost/v1/host >/dev/null
              # Verify clientsGroup can traverse runtimeDir and connect to client.sock.
              [ "$(stat -c '%G %a' ${escapeShellArg assistant.runtimeDir})" = "${assistant.clientsGroup} 710" ]
              [ "$(stat -c '%G %a' ${escapeShellArg assistant.clientSocketPath})" = "${assistant.clientsGroup} 660" ]
              ${optionalString (gw.enable && servedAddons != [ ]) (
                servedAddons
                |> map (n: ''
                  for _ in $(seq 40); do
                    systemctl is-active --quiet ${prefix}-addon-${n}.service && break
                    sleep 1
                  done
                  systemctl is-active --quiet ${prefix}-addon-${n}.service
                '')
                |> concatStringsSep "\n"
              )}
              ${optionalString gw.enable ''
                # Gateway state is 0700 to its own user, so check systemd's root-evaluated
                # ConditionPathExists (admin.token + web assets) before probing the port.
                if [ "$(systemctl show -P ConditionResult ${gatewayUnit}.service)" = "yes" ]; then
                  for _ in $(seq 40); do
                    curl -fsS -m3 http://127.0.0.1:${toString gw.port}/ >/dev/null && break
                    sleep 1
                  done
                  curl -fsS -m3 http://127.0.0.1:${toString gw.port}/ >/dev/null
                fi
              ''}
              ${optionalString a2aServe ''
                if [ -s ${a2aCfg.tokenFile} ] && [ -s ${a2aCfg.peersFile} ]; then
                  for _ in $(seq 40); do
                    systemctl is-active --quiet ${prefix}-addon-a2a.service && break
                    sleep 1
                  done
                  systemctl is-active --quiet ${prefix}-addon-a2a.service
                fi
              ''}
              ${optionalString (assistant.hippo2Unit != null) ''
                for _ in $(seq 40); do
                  systemctl is-active --quiet ${assistant.hippo2Unit} && break
                  sleep 1
                done
                systemctl is-active --quiet ${assistant.hippo2Unit}
              ''}
            '';
          };
        }
        // optionalAttrs assistant.bootstrap.enable (
          let
            bs = assistant.bootstrap;
            ms = bs.mainSession;
            runuser = getExe' pkgs.util-linux "runuser";
            curl = getExe pkgs.curl;
            jq = getExe pkgs.jq;
            basename = getExe' pkgs.coreutils "basename";
            chmod = getExe' pkgs.coreutils "chmod";
            chown = getExe' pkgs.coreutils "chown";
            dirname = getExe' pkgs.coreutils "dirname";
            install = getExe' pkgs.coreutils "install";
            mktemp = getExe' pkgs.coreutils "mktemp";
            mv = getExe' pkgs.coreutils "mv";
            rm = getExe' pkgs.coreutils "rm";
            seq = getExe' pkgs.coreutils "seq";
            sleep = getExe' pkgs.coreutils "sleep";
          in
          {
            "${prefix}-bootstrap" = {
              description = "Bootstrap credentials and main session for ${name}";
              wantedBy = singleton "multi-user.target";
              after = singleton "${coreUnit}.service";
              wants = singleton "${coreUnit}.service";
              before =
                optionals gw.enable (singleton "${gatewayUnit}.service")
                ++ optionals a2aServe (singleton "${prefix}-addon-a2a.service")
                ++ singleton "${prefix}-ready.service"
                ++ optionals (assistant.hippo2Unit != null) (singleton assistant.hippo2Unit);
              unitConfig.ConditionFileIsExecutable = core;
              serviceConfig = {
                Type = "oneshot";
                RemainAfterExit = true;
              };
              script = ''
                set -euo pipefail

                run_core() {
                  ${runuser} -u ${escapeShellArg assistant.user} -- \
                    ${core} \
                    --runtime-dir ${escapeShellArg assistant.runtimeDir} \
                    --data-dir ${escapeShellArg assistant.dataDir} \
                    "$@"
                }

                mint_token() {
                  local cred_name=$1 scope=$2 reach=$3 path=$4 owner=$5
                  if [ -s "$path" ]; then
                    return 0
                  fi
                  local dir tmp token
                  dir=$(${dirname} "$path")
                  if [ ! -d "$dir" ]; then
                    ${install} -d -m 0700 -o "''${owner%%:*}" -g "''${owner#*:}" "$dir"
                  fi
                  run_core credential revoke "$cred_name" >/dev/null 2>&1 || true
                  token=$(run_core --json credential add "$cred_name" --scope "$scope" --reach "$reach" | ${jq} -er .token)
                  tmp=$(${mktemp} "$dir/.$(${basename} "$path").XXXXXX")
                  if ! (
                    umask 077
                    printf '%s\n' "$token" > "$tmp"
                    ${chown} "$owner" "$tmp"
                    ${chmod} 0600 "$tmp"
                    ${mv} -f "$tmp" "$path"
                  ); then
                    ${rm} -f "$tmp"
                    return 1
                  fi
                }

                for _ in $(${seq} 30); do
                  if ${runuser} -u ${escapeShellArg assistant.user} -- \
                    ${curl} -fsS -m2 --unix-socket ${escapeShellArg assistant.socketPath} http://localhost/v1/host >/dev/null 2>&1; then
                    break
                  fi
                  ${sleep} 1
                done
                ${runuser} -u ${escapeShellArg assistant.user} -- \
                  ${curl} -fsS -m2 --unix-socket ${escapeShellArg assistant.socketPath} http://localhost/v1/host >/dev/null

                ${optionalString gw.enable ''
                  mint_token gateway admin,read,operate,approve all ${escapeShellArg gwToken} ${escapeShellArg "${gw.user}:${gw.group}"}
                ''}
                ${optionalString a2aServe ''
                  mint_token a2a read,operate all ${escapeShellArg a2aCfg.tokenFile} ${escapeShellArg "${assistant.user}:${assistant.group}"}
                ''}
                ${optionalString (bs.hippo2TokenFile != null) ''
                  mint_token hippo2 read all ${escapeShellArg bs.hippo2TokenFile} ${escapeShellArg bs.hippo2Owner}
                ''}
                ${optionalString (ms != null) ''
                  sessions=$(run_core --json session list)
                  if ! printf '%s\n' "$sessions" | ${jq} -se 'any(.[]; .state != "closed" and (.labels.role // null) == "main")' >/dev/null; then
                    run_core session start \
                      --harness ${escapeShellArg ms.harness} \
                      --cwd ${escapeShellArg ms.cwd} \
                      --mode ${escapeShellArg ms.mode} \
                      --label role=main \
                      --label title=Main >/dev/null
                  else
                    for sid in $(
                      printf '%s\n' "$sessions" \
                        | ${jq} -sr --arg mode ${escapeShellArg ms.mode} \
                            '.[] | select(.state == "idle" and ((.labels.role // null) == "main" or .ephemeral == true) and (.mode // "") != $mode) | .id'
                    ); do
                      run_core session update "$sid" --mode ${escapeShellArg ms.mode} >/dev/null || true
                    done
                  fi
                ''}
              '';
            };
          }
        );
    in
    {
      systemd.services = mkMerge (enabledAssistants |> mapAttrsToList mkLifecycle);
    };
}
