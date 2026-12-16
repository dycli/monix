# Keep man pages for local CLI reference; drop the bulky NixOS manual,
# GNU info pages, and HTML docs so switches build faster and take less space.
{ self, ... }:
{
  flake.commonModules.default = self.commonModules.documentation;
  flake.commonModules.documentation = {
    documentation = {
      man.enable = true;
      doc.enable = false;
      info.enable = false;
    };
  };

  flake.nixosModules.default = self.nixosModules.documentation-linux;
  flake.nixosModules.documentation-linux = {
    documentation.nixos.enable = false;
  };
}
