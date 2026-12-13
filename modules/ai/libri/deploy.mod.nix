# Aggregated Stage 2 deployment targets for `deploy_libri.sh`, polkit rules
# letting the seat restart managed assistant units, and `/var/lib/libri-build`.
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
      inherit (lib.attrsets) attrNames attrValues filterAttrs;
      inherit (lib.lists)
        concatMap
        elem
        filter
        optionals
        singleton
        sort
        unique
        ;
      inherit (lib.strings) concatMapStringsSep concatStringsSep;

      common = import ./common.nix {
        inherit
          config
          inputs
          lib
          pkgs
          ;
      };
      inherit (common)
        addonsBuild
        enabledAssistants
        seat
        servedAddonNames
        stdAddonNames
        ;

      deployAddons =
        (
          enabledAssistants
          |> attrValues
          |> concatMap (
            assistant:
            (assistant.addons |> filterAttrs (n: a: elem n stdAddonNames && a.enable) |> attrNames)
            ++ optionals assistant.addons.connect.enable (singleton "connect")
          )
        )
        ++ config.libri.deploy.extraAddons
        |> unique
        |> sort (a: b: a < b);

      deployServedAddons =
        enabledAssistants
        |> attrValues
        |> concatMap (
          assistant:
          let
            prefix = assistant.unitPrefix;
            served = servedAddonNames |> filter (n: assistant.addons.${n}.enable);
          in
          optionals assistant.gateway.enable (map (n: "${prefix}-addon-${n}:${n}") served)
          ++ optionals assistant.a2a.enable (singleton "${prefix}-addon-a2a:a2a")
        );

      deployCores = enabledAssistants |> attrValues |> map (assistant: "${assistant.unitPrefix}-core");

      deployGateways =
        enabledAssistants
        |> attrValues
        |> filter (assistant: assistant.gateway.enable)
        |> map (assistant: "${assistant.unitPrefix}-gateway:${toString assistant.gateway.port}");

      stage2ManagedUnits =
        enabledAssistants
        |> attrValues
        |> concatMap (
          assistant:
          let
            prefix = assistant.unitPrefix;
            served = servedAddonNames |> filter (n: assistant.addons.${n}.enable);
          in
          singleton "${prefix}-core.service"
          ++ optionals assistant.gateway.enable (
            singleton "${prefix}-gateway.service" ++ map (n: "${prefix}-addon-${n}.service") served
          )
          ++ optionals assistant.a2a.enable (singleton "${prefix}-addon-a2a.service")
        );
    in
    {
      systemd.tmpfiles.settings.yeoman-builds = {
        "/var/lib/libri-build".d = {
          user = seat.user;
          group = seat.user;
          mode = "0755";
        };
        ${addonsBuild}.d = {
          user = seat.user;
          group = seat.user;
          mode = "0755";
        };
      };

      security.polkit.extraConfig = ''
        polkit.addRule(function (action, subject) {
          if (action.id == "org.freedesktop.systemd1.manage-units" &&
              [${
                concatMapStringsSep ", " (unit: ''"${unit}"'') stage2ManagedUnits
              }].indexOf(action.lookup("unit")) >= 0 &&
              ["start", "stop", "restart"].indexOf(action.lookup("verb")) >= 0 &&
              subject.user == "${seat.user}") {
            return polkit.Result.YES;
          }
        });
      '';

      systemd.services.libri-deploy.environment = {
        DEPLOY_LIBRI_CORES = concatStringsSep " " deployCores;
        DEPLOY_LIBRI_GATEWAYS = concatStringsSep " " deployGateways;
        DEPLOY_LIBRI_ADDONS = concatStringsSep " " deployAddons;
        DEPLOY_LIBRI_SERVED_ADDONS = concatStringsSep " " deployServedAddons;
      };
    };
}
