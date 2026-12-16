# Shared constants and per-assistant helpers for the Stage 2 Libri modules.
{
  config,
  inputs,
  lib,
  pkgs,
}:
let
  inherit (lib.attrsets)
    attrValues
    filterAttrs
    mapAttrsToList
    optionalAttrs
    ;
  inherit (lib.lists)
    elem
    filter
    last
    singleton
    ;
  inherit (lib.strings)
    concatStringsSep
    escapeShellArg
    hasSuffix
    readFile
    splitString
    ;
  inherit (lib.ship) fences topology;

  seat = topology.seat;
  core = "${seat.libriBuild}/bin/libri-core";
  addonsBuild = seat.libriAddonsBuild;
  addonBinary = name: "${addonsBuild}/${name}/bin/libri-${name}";
  gatewayWeb = "${seat.libriBuild}/web";
  # Server-sent events stream as they come; uploads match the web view's cap.
  proxyExtra = "proxy_buffering off; client_max_body_size 100m;";
  libriPackages = inputs.libri.packages.${pkgs.stdenv.hostPlatform.system} or { };

  # Standard stdio MCP add-ons packaged individually in the Libri flake.
  stdAddonNames = [
    "files"
    "lists"
    "boards"
    "pages"
    "search"
    "image"
    "mail"
    "a2a"
    "speech"
    "layout"
    "ui"
    "computer"
    "desktop"
  ];

  # Add-ons that also serve HTTP over a Unix socket to a gateway.
  servedAddonNames = [
    "boards"
    "pages"
    "lists"
    "files"
    "speech"
    "layout"
    "desktop"
  ];

  # The resolver on loopback and the internet for outbound HTTPS; not the
  # tailnet, the LAN or the seat's loopback address.
  fence = {
    IPAddressAllow = fences.loopback;
    IPAddressDeny = fences.internetOnlyDeny ++ singleton "127.0.0.0/8";
  };

  # A program on a user's PATH with its service's settings as defaults, in
  # any shell, login or not, so a command reaches the store and daemon the
  # service does.
  seatCommand =
    name: environment: program:
    pkgs.writeShellScriptBin name (
      (
        environment
        |> mapAttrsToList (variable: value: "export ${variable}=\${${variable}:-${escapeShellArg value}}")
      )
      ++ singleton "exec ${program} \"$@\""
      |> concatStringsSep "\n"
    );

  yeomanImageMcp = pkgs.writers.writePython3Bin "yeoman-image-mcp" {
    libraries = singleton pkgs.python3Packages.mcp;
    flakeIgnore = singleton "E501";
  } (readFile ../assistant-image.py);

  enabledAssistants = config.libri.assistants |> filterAttrs (_: assistant: assistant.enable);

  # Derived paths, add-on sets, and environments for one enabled assistant.
  assistantInfo =
    assistant:
    let
      prefix = assistant.unitPrefix;
      gw = assistant.gateway;
      gwState = "/var/lib/${prefix}-gateway";
      gwToken = "${gwState}/admin.token";
      gwProxySocket = "/run/${prefix}-gateway/proxy.sock";

      enabledStdAddons =
        assistant.addons |> filterAttrs (addonName: addon: elem addonName stdAddonNames && addon.enable);
      speechCfg = assistant.addons.speech;
      speechLocal = speechCfg.provider == "local";
      connectCfg = assistant.addons.connect;
      connectDir =
        if connectCfg.dir != null then connectCfg.dir else connectCfg.environment.LIBRI_CONNECT_DIR or null;

      addonEnvironment =
        addonName:
        if addonName == "connect" then
          connectCfg.environment // optionalAttrs (connectDir != null) { LIBRI_CONNECT_DIR = connectDir; }
        else
          assistant.addons.${addonName}.environment
          // optionalAttrs (addonName == "speech") (
            {
              LIBRI_SPEECH_PROVIDER = speechCfg.provider;
            }
            // optionalAttrs (speechLocal && libriPackages ? speech-models) {
              LIBRI_SPEECH_MODELS_DIR = "${libriPackages.speech-models}";
            }
            // optionalAttrs (speechCfg.idleUnloadSecs != null) {
              LIBRI_SPEECH_IDLE_UNLOAD_SECS = toString speechCfg.idleUnloadSecs;
            }
            // optionalAttrs speechCfg.warmOnStart {
              LIBRI_SPEECH_WARM_ON_START = "true";
            }
            // optionalAttrs (speechCfg.hexSocket != null) {
              LIBRI_SPEECH_HEX_SOCKET = speechCfg.hexSocket;
            }
          );

      servedAddons = servedAddonNames |> filter (addonName: enabledStdAddons ? ${addonName});
      addonSocket = addonName: "/run/${prefix}-addons/${addonName}/${addonName}.sock";
      addonStores =
        addonName:
        assistant.addons.${addonName}.environment
        |> filterAttrs (variable: _: hasSuffix "_DIR" variable || hasSuffix "_STATE" variable)
        |> attrValues;
      addonCredentials =
        addonName:
        assistant.addons.${addonName}.environment
        |> filterAttrs (variable: _: hasSuffix "_TOKEN_FILE" variable)
        |> attrValues;
      addonCallsOut = addonName: addonName == "speech" && !speechLocal;

      a2aCfg = assistant.a2a;
      a2aListen = if a2aCfg.listen != null then a2aCfg.listen else "127.0.0.1:${toString a2aCfg.port}";
      a2aPort = last (splitString ":" a2aListen);
      a2aName =
        if a2aCfg.name != null then
          a2aCfg.name
        else
          assistant.addons.a2a.environment.LIBRI_A2A_NAME or null;
    in
    {
      inherit
        prefix
        gw
        gwState
        gwToken
        gwProxySocket
        enabledStdAddons
        speechLocal
        connectCfg
        connectDir
        addonEnvironment
        servedAddons
        addonSocket
        addonStores
        addonCredentials
        addonCallsOut
        a2aCfg
        a2aListen
        a2aPort
        a2aName
        ;
      coreUnit = "${prefix}-core";
      gatewayUnit = "${prefix}-gateway";
      gwDomain = gw.domain;
      wikiCfg = assistant.addons.wiki;
      yeomanImageCfg = assistant.addons.yeomanImage;
      a2aServe = a2aCfg.enable;
      gatewayEnvironment = {
        LIBRI_SOCKET = assistant.clientSocketPath;
        LIBRI_GATEWAY_STATE = "${gwState}/gateway.sqlite";
        LIBRI_GATEWAY_TOKEN_FILE = gwToken;
        LIBRI_GATEWAY_URL = "https://${gw.domain}";
      };
    };
in
{
  inherit
    seat
    core
    addonsBuild
    addonBinary
    gatewayWeb
    proxyExtra
    stdAddonNames
    servedAddonNames
    fence
    seatCommand
    yeomanImageMcp
    enabledAssistants
    assistantInfo
    ;
}
