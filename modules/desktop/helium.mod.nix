# Helium browser (imputnet/helium) as a secondary desktop browser alongside
# Brave: pinned x86_64 AppImage via nvfetcher on Linux desktops, and the
# official `helium-browser` Homebrew cask on macOS desktops.
{ self, ... }:
{
  flake.nixosModules.desktop = self.nixosModules.helium;
  flake.nixosModules.helium =
    { lib, ... }:
    let
      source = (lib.importJSON ../../_sources/generated.json).helium;
      inherit (lib.lists) singleton;
    in
    {
      nixpkgs.overlays = singleton (
        final: _:
        let
          pname = "helium";
          inherit (source) version;
          src = final.fetchurl {
            inherit (source.src) url;
            hash = source.src.sha256;
          };
          extracted = final.appimageTools.extractType2 {
            inherit pname version src;
          };
        in
        {
          helium = final.appimageTools.wrapType2 {
            inherit pname version src;
            extraInstallCommands = ''
              install -Dm444 ${extracted}/helium.desktop $out/share/applications/helium.desktop
              substituteInPlace $out/share/applications/helium.desktop \
                --replace-quiet 'Exec=AppRun' 'Exec=helium --ozone-platform-hint=auto' \
                --replace-quiet 'Exec=helium' 'Exec=helium --ozone-platform-hint=auto'
              if [ -d ${extracted}/usr/share/icons ]; then
                cp -r --no-preserve=mode ${extracted}/usr/share/icons $out/share/
              elif [ -f ${extracted}/helium.png ]; then
                install -Dm444 ${extracted}/helium.png $out/share/icons/hicolor/256x256/apps/helium.png
              fi
            '';
            meta = {
              description = "Private, fast, ungoogled Chromium web browser";
              homepage = "https://helium.computer/";
              mainProgram = "helium";
            };
          };
        }
      );
    };

  flake.darwinModules.desktop = self.darwinModules.helium-darwin;
  flake.darwinModules.helium-darwin =
    { lib, ... }:
    {
      homebrew.casks = lib.lists.singleton "helium-browser";
    };
}
