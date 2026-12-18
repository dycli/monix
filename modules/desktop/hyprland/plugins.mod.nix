# Hyprland plugins: hyprbars (titlebars) and hy3 (manual tiling), plus all
# plugin-coupled configuration.
#
# A store-path change here makes the next switch live-unload and reload the
# plugin inside the running compositor, which is unreliable upstream; re-log in
# rather than trusting the swap.
{ ... }:
{
  flake.homeModules.hyprland =
    { pkgs, ... }:
    {
      wayland.windowManager.hyprland = {
        # Nixpkgs builds these plugins against its own compositor package.
        plugins = [
          pkgs.hyprlandPlugins.hyprbars
          pkgs.hyprlandPlugins.hy3
        ];

        # Plugin-coupled config belongs in these guarded blocks, not in
        # settings: hl.plugin.load only registers a path and the .so loads
        # after the config's first execution, leaving hl.plugin.* nil for that
        # whole pass. hyprbars' init then calls reloadConfig and the second
        # pass applies these.
        extraConfig = ''
          if hl.plugin.hyprbars then
            -- Mac OS 9 Platinum greys. bar_precedence_over_border wraps the
            -- border around bar+window; the like-colored top segment vanishes
            -- into the bar (appearance.mod.nix borders match). Button
            -- alignment is global; there is no per-button side.
            hl.config({
              plugin = {
                hyprbars = {
                  bar_height = 25,
                  bar_color = "rgb(cccccc)",
                  bar_title_enabled = false,
                  bar_text_font = "ComicCodeLigatures Nerd Font",
                  bar_button_padding = 7,
                  bar_precedence_over_border = true,
                  bar_buttons_alignment = "left",
                },
              },
            })

            -- Inactive-window grey; focus rules re-evaluate on every focus
            -- change. Plugin rule effects require the string keys.
            hl.window_rule({
              match = { focus = false },
              ["hyprbars:bar_color"] = "rgb(dddddd)",
            })

            -- Declaration order reads left-to-right on screen. A transparent
            -- bg_color draws no box; hit detection is size-based. Every field
            -- is required. Actions spawn as shell commands, and under the Lua
            -- config `hyprctl dispatch` takes Lua expressions — legacy
            -- dispatcher syntax fails silently.
            --
            -- size = 23 renders at round(23 * 0.62) = 14px in Hyprland's 72 DPI
            -- text renderer, matching Quickshell's Style.iconFontSize (14px).
            hl.plugin.hyprbars.add_button({
              bg_color = "rgba(00000000)",
              fg_color = "rgb(222222)",
              size = 23,
              icon = "󰖭",
              action = "hyprctl dispatch 'hl.dsp.window.close()'",
            })
            hl.plugin.hyprbars.add_button({
              bg_color = "rgba(00000000)",
              fg_color = "rgb(222222)",
              size = 23,
              icon = "󰖯",
              action = [=[hyprctl dispatch 'hl.dsp.window.fullscreen({ mode = "maximized" })']=],
            })
            hl.plugin.hyprbars.add_button({
              bg_color = "rgba(00000000)",
              fg_color = "rgb(222222)",
              size = 23,
              icon = "󰖲",
              action = "hyprctl eval 'floating_panes.toggle_float()'",
            })
          end
        '';
      };
    };
}
