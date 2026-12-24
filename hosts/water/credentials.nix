# water's credential store: secret declarations and the role options that
# consume them. Host-side because the ciphertext is encrypted to this host's
# key.
{ config, lib, ... }:
let
  inherit (lib.lists) singleton;

  # Libri's web tools and the core's search add-on, through the key proxy.
  searchSockets = {
    LIBRI_SEARCH_SOCKET = "/run/key-proxy/parallel.sock";
    LIBRI_EXA_SOCKET = "/run/key-proxy/exa.sock";
    LIBRI_BRAVE_SOCKET = "/run/key-proxy/brave.sock";
  };
in
{
  users.users.${config.primaryUser}.hashedPasswordFile = config.secrets.katara-password.path;

  media.sabnzbdSecretsFile = config.secrets.sabnzbd-secrets.path;

  shipCameras.envFile = config.secrets.frigate-env.path;

  shipProxy.acmeTokenFile = config.secrets.cloudflare-dns-token.path;

  matrix.registrationTokenEnvFile = config.secrets.matrix-registration-env.path;
  matrix.tunnelTokenFile = config.secrets.matrix-cloudflare-tunnel-token.path;
  immich.tunnelTokenFile = config.secrets.immich-cloudflare-tunnel-token.path;

  gitMirror.tokenFile = config.secrets.git-mirror-token.path;
  switcharoo.githubTokenFile = config.secrets.git-mirror-token.path;

  binaryCache.signKeyFile = config.secrets.binary-cache-key.path;

  money.keysFile = config.secrets.plaid-env.path;
  money.environment = "production";

  services.chute.tokenFile = config.secrets.chute-token.path;
  services.chute.adminTailscaleEnvFile = config.secrets.tailnet-owner.path;
  libri.assistants.bridge.gateway.tailnetOwnersEnvFile = config.secrets.tailnet-owner.path;
  tern.accessFile = config.secrets.tern-access.path;

  services.hob = {
    photos = {
      immichUrl = "http://127.0.0.1:2283";
      apiKeyFile = config.secrets.frame-immich-key.path;
      album = "frame";
    };
    calendar.accountsFile = config.secrets.frame-caldav-json.path;
    # Portsmouth, NH.
    weather = {
      latitude = 43.07;
      longitude = -70.76;
    };
  };

  # Parallel's search and fetch, as Libri's web tools call its MCP server. The
  # same key would open Parallel's paid Task and FindAll APIs; the proxy refuses them.
  keyProxy.routes.parallel = {
    host = "search.parallel.ai";
    secret = "parallel-key";
    allow = singleton "POST /mcp";
  };

  # Exa's search and page contents only; the same key opens its paid Answer
  # and Research APIs, which the proxy refuses.
  keyProxy.routes.exa = {
    host = "api.exa.ai";
    secret = "exa-key";
    header = "x-api-key";
    prefix = "";
    allow = [
      "POST /search"
      "POST /contents"
    ];
  };

  # Brave's web search only; a query string follows the path.
  keyProxy.routes.brave = {
    host = "api.search.brave.com";
    secret = "brave-search-key";
    header = "X-Subscription-Token";
    prefix = "";
    allow = singleton "~^GET /res/v1/web/search([?]|$)";
  };

  # Gemini Decisions API only (rubric/classification scoring without exposing
  # generative endpoints or the raw Gemini API key to callers).
  keyProxy.routes.gemini_decisions = {
    host = "generativelanguage.googleapis.com";
    secret = "gemini-api-key";
    header = "x-goog-api-key";
    prefix = "";
    allow = singleton "POST /v1beta/decisions";
  };

  secrets = {
    binary-cache-key.file = ./secrets/binary-cache-key.age;
    katara-password.file = ./secrets/katara-password.age;
    matrix-registration-env.file = ./secrets/matrix-registration.env.age;
    agent-claude-token.file = ./secrets/agent-claude-token.age;
    anthropic-api-key.file = ./secrets/anthropic-api-key.age;
    yeoman-home-token.file = ./secrets/yeoman-home-token.age;
    matrix-cloudflare-tunnel-token.file = ./secrets/matrix-cloudflare-tunnel-token.age;
    immich-cloudflare-tunnel-token.file = ./secrets/immich-cloudflare-tunnel-token.age;
    cloudflare-dns-token = {
      file = ./secrets/cloudflare-dns-token.env.age;
      owner = "acme";
    };
    frigate-env.file = ./secrets/frigate.env.age;
    git-mirror-token.file = ./secrets/git-mirror-token.age;
    frame-immich-key.file = ./secrets/frame-immich-key.age;
    frame-caldav-json.file = ./secrets/frame-caldav.json.age;
    plaid-env.file = ./secrets/plaid.env.age;
    gdrive-rclone-conf.file = ./secrets/gdrive-rclone.conf.age;
    # Raw Cloudflare tokens: one the seat reads, one able to deploy
    # libri-is-site and libri-app.
    cloudflare-read-token.file = ./secrets/cloudflare-read-token.age;
    libri-publish-cloudflare-token.file = ./secrets/libri-publish-cloudflare-token.age;
    # Web search API keys, bare and root's. Libri reaches each through the key proxy.
    parallel-key.file = ./secrets/parallel-key.age;
    exa-key.file = ./secrets/exa-key.age;
    brave-search-key.file = ./secrets/brave-search-key.age;
    sabnzbd-secrets = {
      file = ./secrets/sabnzbd-secrets.ini.age;
      owner = "sabnzbd";
    };
    chute-token = {
      file = ./secrets/chute-token.age;
      owner = config.primaryUser;
      group = "chute";
      mode = "0440";
    };
    gemini-api-key = {
      file = ./secrets/gemini-api-key.age;
      owner = config.primaryUser;
      group = "parasail";
      mode = "0440";
    };
    tailnet-owner.file = ./secrets/tailnet-owner.env.age;
    tern-access.file = ./secrets/tern-access.toml.age;
  };

  # This agenix pin has no restartUnits, so each encrypted source is an
  # explicit trigger on its long-running consumer; oneshots need none.
  systemd.services = {
    matrix-tunnel.restartTriggers = singleton ./secrets/matrix-cloudflare-tunnel-token.age;
    immich-tunnel.restartTriggers = singleton ./secrets/immich-cloudflare-tunnel-token.age;
    hob.restartTriggers = [
      ./secrets/frame-immich-key.age
      ./secrets/frame-caldav.json.age
    ];
    money.restartTriggers = singleton ./secrets/plaid.env.age;
    sabnzbd.restartTriggers = singleton ./secrets/sabnzbd-secrets.ini.age;
    tuwunel.restartTriggers = singleton ./secrets/matrix-registration.env.age;
    frigate.restartTriggers = singleton ./secrets/frigate.env.age;
    go2rtc.restartTriggers = singleton ./secrets/frigate.env.age;
    chute.restartTriggers = [
      ./secrets/chute-token.age
      ./secrets/tailnet-owner.env.age
    ];
    libri-gateway.restartTriggers = singleton ./secrets/tailnet-owner.env.age;
    tern-remote.restartTriggers = singleton ./secrets/tern-access.toml.age;
  };
  libri.assistants.bridge.addons.search.environment = searchSockets;
  nas.offsiteRcloneConfigFile = config.secrets.gdrive-rclone-conf.path;
  news.decisionsSocket = "/run/key-proxy/gemini_decisions.sock";
  services.parasail.geminiKeyFile = config.secrets.gemini-api-key.path;
}
