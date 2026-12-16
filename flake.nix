{
  description = "NixOS configuration (Dendritic, single-repo, modular)";

  inputs.nixpkgs = {
    url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  inputs.nixos-hardware = {
    url = "github:NixOS/nixos-hardware/master";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  inputs.flake-parts = {
    url = "github:hercules-ci/flake-parts";
    inputs.nixpkgs-lib.follows = "nixpkgs";
  };

  inputs.home-manager = {
    url = "github:nix-community/home-manager";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  inputs.disko = {
    url = "github:nix-community/disko";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  # macOS hosts: lib.ship.darwinHost builds them with darwinSystem.
  inputs.nix-darwin = {
    url = "github:nix-darwin/nix-darwin";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  # Homebrew for macOS GUI apps. Its taps are inputs, so a switch installs
  # what the lock names.
  inputs.nix-homebrew.url = "github:zhaofengli/nix-homebrew";

  inputs.homebrew-core = {
    url = "github:homebrew/homebrew-core";
    flake = false;
  };

  inputs.homebrew-cask = {
    url = "github:homebrew/homebrew-cask";
    flake = false;
  };

  # Hex's own tap; its release pushes the cask here.
  inputs.homebrew-anomalyco = {
    url = "github:anomalyco/homebrew-tap";
    flake = false;
  };

  inputs.agenix = {
    url = "github:ryantm/agenix";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  # Follows so the platform-theme plugin builds against the same Qt as
  # the applications loading it.
  inputs.hyprqt6engine = {
    url = "github:hyprwm/hyprqt6engine";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  # KColorScheme source only.
  inputs.whitesur-kde = {
    url = "github:vinceliuice/WhiteSur-kde";
    flake = false;
  };

  inputs.nix4nvchad = {
    url = "github:nix-community/nix4nvchad";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  inputs.microvm = {
    url = "github:microvm-nix/microvm.nix";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  inputs.nix-minecraft = {
    url = "github:Infinidoge/nix-minecraft";
    inputs.nixpkgs.follows = "nixpkgs";
    inputs.flake-compat.follows = "";
  };

  # Cargo.lock to one derivation per crate (buildRustCrate), so editing a
  # crate rebuilds only that crate, not its dependency tree.
  inputs.crate2nix = {
    url = "github:nix-community/crate2nix";
    inputs.cachix.follows = "";
    inputs.flake-compat.follows = "";
    inputs.flake-parts.follows = "flake-parts";
    inputs.nix-test-runner.follows = "";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  # The assistant Water runs. The repository is private and Nix holds no
  # GitHub token, so this fetches over HTTPS through git, whose credential
  # helper is the seat's gh sign-in; a deploy, run as root, finds the locked
  # source already in the store by its hash.
  inputs.libri = {
    url = "git+https://github.com/dycli/libri?ref=main";
    inputs.nixpkgs.follows = "nixpkgs";
    inputs.crate2nix.follows = "crate2nix";
  };

  # The seat's memory daemon. Private, so fetched as libri is.
  inputs.hippo2 = {
    url = "git+https://github.com/dycli/hippo2?ref=main";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  # Cross-device shared clipboard and file drop. Private, so fetched as libri is.
  inputs.chute = {
    url = "git+https://github.com/dycli/chute?ref=main";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  # hob, the house's backend. Private, so fetched as libri is.
  inputs.hob = {
    url = "git+https://github.com/dycli/hob?ref=main";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  # Dylan's job catalog: its nightly pull. Private, so fetched as libri is.
  inputs.jobmaxxer = {
    url = "git+https://github.com/dycli/jobmaxxer?ref=main";
    inputs.nixpkgs.follows = "nixpkgs";
    inputs.crate2nix.follows = "crate2nix";
  };

  # Real-time desktop guide, driver, and headless MCP. Private, so fetched as libri is.
  inputs.parasail = {
    url = "git+https://github.com/dycli/parasail?ref=main";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  # Must follow nixpkgs: a separate glibc stops Vulkan and the window.
  inputs.hex = {
    url = "github:anomalyco/hex";
    inputs.nixpkgs.follows = "nixpkgs";
    inputs.home-manager.follows = "home-manager";
  };

  # Not following our nixpkgs keeps numtide's builds reproducible as published.
  inputs.llm-agents.url = "github:numtide/llm-agents.nix";

  outputs =
    inputs:
    let
      lib = import ./lib inputs;

      inherit (lib.attrsets) filterAttrs mapAttrs' nameValuePair;
      inherit (lib.strings) hasSuffix removeSuffix;

      # Required arguments of flake-parts' lib.nix entry point.
      flakePartsModules =
        directory:
        mapAttrs' (name: _: nameValuePair (removeSuffix ".nix" name) "${directory}/${name}") (
          filterAttrs (name: _: hasSuffix ".nix" name) (builtins.readDir directory)
        );
    in
    (import "${inputs.flake-parts}/lib.nix" {
      inherit lib;
      builtinModules = flakePartsModules "${inputs.flake-parts}/modules";
      extraModules = flakePartsModules "${inputs.flake-parts}/extras";
    }).mkFlake
      {
        inherit inputs;
      }
      (
        { lib, ... }:
        {
          # Every *.mod.nix in the tree is a flake-parts module; no central
          # import list.
          imports = lib.lists.filter (lib.strings.hasSuffix ".mod.nix") (
            lib.filesystem.listFilesRecursive ./.
          );
        }
      );
}
