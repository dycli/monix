# Cloudflare's hosted API MCP server (Code Mode: search and execute over the
# whole API) for the seat, on a read-only account token ("Read all
# resources"): zones, DNS, tunnels, Access, registrar, certificates. The
# clients speak stdio to mcp-proxy, which reads the token from its
# environment, so it stays out of every client config and process argv.
#
# Cloudflare's tool schemas carry ECMAScript regex patterns (lookaheads in
# workers_diagram and submit_feedback) that a Go harness compiles with RE2
# and refuses, failing its whole toolbox. jq drops, from each tools/list
# answer only, every pattern RE2 cannot read; all else passes unchanged.
{ self, ... }:
{
  flake.nixosModules.seat = self.nixosModules.cloudflare-mcp;
  flake.nixosModules.cloudflare-mcp =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      inherit (lib.lists) singleton;
      inherit (lib.meta) getExe;
      inherit (lib.ship.topology) seat;

      # Lookaround, atomic groups and backreferences: what RE2 lacks.
      re2Safe = pkgs.writeText "cloudflare-mcp-re2-safe.jq" ''
        def safe:
          walk(
            if type == "object" and (.pattern | type) == "string"
              and (.pattern | test("\\(\\?(<?[=!]|>)|\\\\[1-9]"))
            then del(.pattern)
            else .
            end
          );
        (try fromjson catch null) as $m
        | if (try ($m.result.tools | type) catch null) == "array"
          then $m | .result.tools |= map(
              (if has("inputSchema") then .inputSchema |= safe else . end)
              | (if has("outputSchema") then .outputSchema |= safe else . end)
            ) | tojson
          else .
          end
      '';

      cloudflareMcp = pkgs.writeShellApplication {
        name = "kestrel-cloudflare-mcp";
        runtimeInputs = singleton pkgs.coreutils;
        text = ''
          API_ACCESS_TOKEN=$(tr -d '\r\n' < ${config.secrets.cloudflare-read-token.path})
          export API_ACCESS_TOKEN
          ${getExe pkgs.mcp-proxy} --transport streamablehttp --log-level WARNING \
            https://mcp.cloudflare.com/mcp \
            | ${getExe pkgs.jq} --raw-input --raw-output --unbuffered --from-file ${re2Safe}
        '';
      };
    in
    {
      users.groups.cloudflare-read = { };
      users.users.${seat.user}.extraGroups = singleton "cloudflare-read";

      secrets.cloudflare-read-token = {
        group = "cloudflare-read";
        mode = "0440";
      };

      environment.systemPackages = singleton cloudflareMcp;
    };
}
