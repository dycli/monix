# Desktop clients for coding agents, kept to compare Libri against. Taken from
# numtide's llm-agents, which tracks upstream daily; nixpkgs lags on T3 Code
# and Paseo and lacks Antigravity Desktop, Claude Desktop and ChatGPT (which
# carries Codex).
{
  self,
  inputs,
  lib,
  ...
}:
{
  flake.nixosModules.desktop = self.nixosModules.agent-desktops;
  flake.darwinModules.desktop = self.darwinModules.agent-desktops;

  flake.homeModules.agent-desktops =
    { pkgs, ... }:
    let
      agents = inputs.llm-agents.packages.${pkgs.stdenv.hostPlatform.system};
    in
    {
      home.packages = [
        agents.antigravity-hub
        agents.t3code
        agents.claude-desktop
        agents.chatgpt
        agents.grok-bot
        agents.opencode2-desktop
      ]
      ++ lib.lists.optional pkgs.stdenv.hostPlatform.isLinux agents.paseo-desktop;
    };
}
