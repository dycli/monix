# agenix rules: secret path to the public keys it is encrypted to. Read by the
# agenix CLI, not imported by the flake. Host secrets carry that host's key
# plus every admin key, so an admin can always rekey.
let
  keys = import ./keys.nix;

  inherit (keys) admin;
  inherit (keys.hosts)
    water
    earth
    fire
    air
    ;

  # Not imported by the flake, so nixpkgs lib.lists.singleton is unavailable
  # here; this is the same one-element-list constructor under a local name.
  singleton = x: [ x ];
in
{
  "hosts/earth/dylan-password.age".publicKeys = singleton earth ++ admin;

  "hosts/air/aang-password.age".publicKeys = singleton air ++ admin;
  "hosts/air/air-tunnel-token.age".publicKeys = singleton air ++ admin;
  "hosts/air/extra-vhosts.conf.age".publicKeys = singleton air ++ admin;

  "hosts/fire/zuko-password.age".publicKeys = singleton fire ++ admin;

  # Paid font, encrypted to every desktop host that ships it.
  "assets/fonts/comic-code.age".publicKeys = [
    water
    earth
    fire
  ]
  ++ admin;

  "hosts/water/secrets/katara-password.age".publicKeys = singleton water ++ admin;
  "hosts/water/secrets/agent-claude-token.age".publicKeys = singleton water ++ admin;
  "secrets/opencode-key.age".publicKeys = [
    water
    fire
    earth
  ]
  ++ admin;
  "secrets/commandcode-key.age".publicKeys = [
    water
    fire
    earth
  ]
  ++ admin;
  "secrets/mistral-key.age".publicKeys = [
    water
    fire
    earth
  ]
  ++ admin;
  "hosts/water/secrets/matrix-registration.env.age".publicKeys = singleton water ++ admin;
  "hosts/water/secrets/matrix-cloudflare-tunnel-token.age".publicKeys = singleton water ++ admin;
  "hosts/water/secrets/immich-cloudflare-tunnel-token.age".publicKeys = singleton water ++ admin;
  # Shared Anthropic API key, raw, used by Suki and abtree.
  "hosts/water/secrets/anthropic-api-key.age".publicKeys = singleton water ++ admin;
  # A Home Assistant long-lived access token, raw, for the assistants' home tools.
  "hosts/water/secrets/yeoman-home-token.age".publicKeys = singleton water ++ admin;
  # INI merged over the declarative config at unit start.
  "hosts/water/secrets/sabnzbd-secrets.ini.age".publicKeys = singleton water ++ admin;
  # CLOUDFLARE_DNS_API_TOKEN=..., Zone→DNS→Edit on su.is, for DNS-01.
  "hosts/water/secrets/cloudflare-dns-token.env.age".publicKeys = singleton water ++ admin;
  # Cloudflare account token, raw, "Read all resources", for the seat's Cloudflare MCP.
  "hosts/water/secrets/cloudflare-read-token.age".publicKeys = singleton water ++ admin;
  # Cloudflare token, raw, that deploys the libri-is-site and libri-app Workers;
  # root's, handed to libri-publish.service alone.
  "hosts/water/secrets/libri-publish-cloudflare-token.age".publicKeys = singleton water ++ admin;
  # FRIGATE_RTSP_PASSWORD=...
  "hosts/water/secrets/frigate.env.age".publicKeys = singleton water ++ admin;
  "hosts/water/secrets/binary-cache-key.age".publicKeys = singleton water ++ admin;
  # Web search API keys, each the bare key: Parallel (search, extract, task,
  # findall, monitor), Exa, Brave Search.
  "hosts/water/secrets/parallel-key.age".publicKeys = singleton water ++ admin;
  "hosts/water/secrets/exa-key.age".publicKeys = singleton water ++ admin;
  "hosts/water/secrets/brave-search-key.age".publicKeys = singleton water ++ admin;
  "hosts/water/secrets/git-mirror-token.age".publicKeys = singleton water ++ admin;
  # Immich API key, raw, album.read + asset.view only, for the frame's photos.
  "hosts/water/secrets/frame-immich-key.age".publicKeys = singleton water ++ admin;
  # The frame's CalDAV account, [{"name","url","username","password"}],
  # a read-only Fastmail app password.
  "hosts/water/secrets/frame-caldav.json.age".publicKeys = singleton water ++ admin;
  # PLAID_CLIENT_ID=..., PLAID_SANDBOX_SECRET=..., PLAID_SECRET=... (production),
  # for the money service only.
  "hosts/water/secrets/plaid.env.age".publicKeys = singleton water ++ admin;
  # rclone.conf with drive.file-scoped OAuth credentials for off-site Restic mirroring.
  "hosts/water/secrets/gdrive-rclone.conf.age".publicKeys = singleton water ++ admin;
  # Bearer token for Chute shared clipboard and file drop.
  "hosts/water/secrets/chute-token.age".publicKeys = singleton water ++ admin;
  # Gemini API key (water-gemini), raw, for Parasail (katara + bridge, never suki).
  "hosts/water/secrets/gemini-api-key.age".publicKeys = singleton water ++ admin;
  # CHUTE_ADMIN_TAILSCALE=... and LIBRI_GATEWAY_TAILNET_OWNER=...
  "hosts/water/secrets/tailnet-owner.env.age".publicKeys = singleton water ++ admin;
  # Tern remote access policy (/etc/tern/access.toml).
  "hosts/water/secrets/tern-access.toml.age".publicKeys = singleton water ++ admin;
}
