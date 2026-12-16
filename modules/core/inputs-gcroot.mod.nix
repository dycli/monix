# Pin every locked flake input in the system closure so scheduled nix.gc
# never evicts private inputs (libri, hippo2, hob, jobmaxxer) that root's
# switcharoo expects to find in the store by hash.
{ self, ... }:
{
  flake.nixosModules.default = self.nixosModules.inputs-gcroot;
  flake.nixosModules.inputs-gcroot =
    { lib, ... }:
    let
      inherit (lib.attrsets) attrValues;
      inherit (lib.lists) elem foldl' singleton;
      inherit (lib.trivial) flip;

      collect =
        collected: parent:
        (parent.inputs or { })
        |> attrValues
        |> flip foldl' collected (
          collected: child:
          if elem "${child}" collected then collected else collect (singleton "${child}" ++ collected) child
        );
    in
    {
      system.extraDependencies = collect [ ] self;
    };
}
