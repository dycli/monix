# Hyprland keybinds. Every bind carries a description: the keybinds overlay
# reads them back via `hyprctl binds -j`, Lua being executed rather than parsed.
{
  flake.homeModules.hyprland =
    {
      config,
      lib,
      osConfig,
      pkgs,
      ...
    }:
    let
      inherit (lib.generators) mkLuaInline;
      inherit (lib.lists) concatMap optionals range;
      inherit (lib.attrsets) recursiveUpdate;
      inherit (lib.meta) getExe getExe';
      inherit (lib.modules) mkOrder;

      hexDictation = "${getExe' config.programs.hex.package "hex"} dictation toggle";
      parasailEnabled = osConfig.services ? parasail && osConfig.services.parasail.enable;
      parasailBin = getExe osConfig.services.parasail.package;
      parasailToggle = getExe osConfig.services.parasail.togglePackage;

      # One hl.bind call per element; opts merges over the description.
      mkBind = keys: dispatcherLua: description: opts: {
        _args = [
          keys
          (mkLuaInline dispatcherLua)
          (recursiveUpdate { inherit description; } opts)
        ];
      };

      terminal = getExe config.desktopApps.terminal.package;
      browser = getExe config.desktopApps.browser.package;
      messenger = getExe config.desktopApps.messenger.package;
      passwordManager = getExe config.desktopApps.passwordManager.package;
      email = getExe config.desktopApps.email.package;
      calculator = getExe pkgs.libqalculate;
      inherit (config.desktopApps) editor;
    in
    {
      wayland.windowManager.hyprland.extraConfig = mkOrder 960 ''
        layout_dispatch = {}
        local scrolling_prev_width = {}

        local function current_layout()
          return hl.get_config("general.layout")
        end

        local function scrolling_column(win)
          if not win or not win.workspace then return {} end
          local col = {}
          for _, candidate in ipairs(hl.get_windows({ workspace = win.workspace, mapped = true })) do
            if not candidate.hidden and not candidate.floating and candidate.monitor == win.monitor
              and math.abs(candidate.at.x - win.at.x) <= 8
              and math.abs(candidate.size.x - win.size.x) <= 8
            then
              table.insert(col, candidate)
            end
          end
          table.sort(col, function(a, b)
            if a.at.y ~= b.at.y then return a.at.y < b.at.y end
            return a.address < b.address
          end)
          return col
        end

        local function nearest_scrolling_preset(ratio)
          local best, best_diff = nil, 0.05
          for _, preset in ipairs({ 0.333, 0.5, 0.667 }) do
            local diff = math.abs(ratio - preset)
            if diff < best_diff then
              best, best_diff = preset, diff
            end
          end
          if best then return best end
          return math.max(0.15, math.min(0.85, math.floor(ratio * 1000 + 0.5) / 1000))
        end

        function layout_dispatch.move(direction)
          if floating_panes.active() then
            floating_panes.move(direction)
          elseif hl.plugin.hy3 and current_layout() == "hy3" then
            hl.plugin.hy3.move_window(direction)()
          else
            hl.dispatch(hl.dsp.window.move({ direction = direction }))
          end
        end

        function layout_dispatch.focus(direction)
          if not floating_panes.active() and hl.plugin.hy3 and current_layout() == "hy3" then
            hl.plugin.hy3.move_focus(direction)()
          else
            hl.dispatch(hl.dsp.focus({ direction = direction }))
          end
        end

        function layout_dispatch.cycle(next)
          if floating_panes.active() then
            floating_panes.cycle(next, false)
          else
            hl.dispatch(hl.dsp.window.cycle_next({ next = next }))
            hl.dispatch(hl.dsp.window.bring_to_top())
          end
        end

        function layout_dispatch.cycle_stack(next)
          if floating_panes.active() then
            floating_panes.cycle(next, true)
            return
          end
          local layout = current_layout()
          if layout == "hy3" and hl.plugin.hy3 then
            hl.plugin.hy3.focus_tab({ direction = next and "right" or "left", wrap = true })()
            return
          end
          local win = hl.get_active_window()
          if win and win.group then
            hl.dispatch(next and hl.dsp.group.next() or hl.dsp.group.prev())
            return
          end
          if layout == "scrolling" and win and not win.floating then
            local col = scrolling_column(win)
            if #col > 1 then
              for i, candidate in ipairs(col) do
                if candidate == win then
                  local target = col[(i - 1 + (next and 1 or -1)) % #col + 1]
                  hl.dispatch(hl.dsp.focus({ window = target }))
                  return
                end
              end
            end
            return
          end
          hl.dispatch(next and hl.dsp.group.next() or hl.dsp.group.prev())
        end

        function layout_dispatch.resize_x(delta)
          if not floating_panes.active() and current_layout() == "scrolling" then
            local win = hl.get_active_window()
            if not (win and win.floating) then
              hl.dispatch(hl.dsp.layout(delta > 0 and "colresize +conf" or "colresize -conf"))
              return
            end
          end
          hl.dispatch(hl.dsp.window.resize({ x = delta, y = 0, relative = true }))
        end

        function layout_dispatch.maximize()
          if floating_panes.active() then
            floating_panes.toggle_maximize()
            return
          end
          if current_layout() == "scrolling" then
            local win = hl.get_active_window()
            if win and not win.floating and win.monitor then
              local m = win.monitor
              local uw = m.mode.width - m.reserved.left - m.reserved.right
              if uw > 0 and win.size.x >= uw * 0.90 then
                local prev = scrolling_prev_width[win.address] or 0.5
                scrolling_prev_width[win.address] = nil
                hl.dispatch(hl.dsp.layout("colresize " .. tostring(prev)))
              else
                if uw > 0 then
                  scrolling_prev_width[win.address] = nearest_scrolling_preset(win.size.x / uw)
                end
                hl.dispatch(hl.dsp.layout("colresize 1.0"))
              end
              return
            end
          end
          hl.dispatch(hl.dsp.window.fullscreen({ mode = "maximized" }))
        end

        function layout_dispatch.toggle_split()
          if floating_panes.active() then return end
          local layout = current_layout()
          if layout == "dwindle" then
            hl.dispatch(hl.dsp.layout("togglesplit"))
          elseif layout == "hy3" and hl.plugin.hy3 then
            hl.plugin.hy3.change_group("opposite")()
          elseif layout == "scrolling" then
            local win = hl.get_active_window()
            if win and not win.floating and #scrolling_column(win) <= 1 then
              local has_left, has_right = false, false
              for _, candidate in ipairs(hl.get_windows({ workspace = win.workspace, mapped = true })) do
                if candidate ~= win and not candidate.hidden and not candidate.floating and candidate.monitor == win.monitor then
                  if candidate.at.x + 8 < win.at.x then has_left = true end
                  if candidate.at.x > win.at.x + 8 then has_right = true end
                end
              end
              if has_left then
                hl.dispatch(hl.dsp.layout("consume_or_expel prev"))
                return
              elseif has_right then
                hl.dispatch(hl.dsp.layout("consume_or_expel next"))
                return
              end
            end
            hl.dispatch(hl.dsp.layout("promote"))
          end
        end

        function layout_dispatch.toggle_group()
          if floating_panes.active() then
            floating_panes.stack_with_previous()
            return
          end
          if current_layout() == "hy3" and hl.plugin.hy3 then
            hl.plugin.hy3.change_group("toggletab")()
          else
            hl.dispatch(hl.dsp.group.toggle())
          end
        end

        function layout_dispatch.neighbor_stack(direction)
          if floating_panes.active() then
            floating_panes.stack_direction(direction)
            return
          end
          local layout = current_layout()
          if layout == "scrolling" then
            hl.dispatch(hl.dsp.layout(direction == "l" and "consume_or_expel prev" or "consume_or_expel next"))
          elseif layout == "hy3" and hl.plugin.hy3 then
            hl.plugin.hy3.move_window(direction, { once = true })()
          else
            local win = hl.get_active_window()
            if win and win.group then
              hl.dispatch(hl.dsp.window.move({ out_of_group = direction }))
            else
              hl.dispatch(hl.dsp.window.move({ into_or_create_group = direction }))
            end
          end
        end

        hl.on("window.close", function(window)
          if window then scrolling_prev_width[window.address] = nil end
        end)

        hl.on("window.destroy", function(window)
          if window then scrolling_prev_width[window.address] = nil end
        end)
      '';

      wayland.windowManager.hyprland.settings.bind = [
        (mkBind "SUPER + RETURN" ''hl.dsp.exec_cmd("${terminal}")'' "Open terminal" { })
        (mkBind "SUPER + SHIFT + RETURN"
          ''hl.dsp.exec_cmd("${terminal} --class=com.mitchellh.ghostty.floating")''
          "Open floating terminal"
          { }
        )
        (mkBind "SUPER + Super_L"
          ''hl.dsp.exec_cmd("${getExe pkgs.quickshell} -p ${../shell/qml} ipc call hud toggle")''
          "Toggle status HUD"
          { release = true; }
        )
        (mkBind "SUPER + Super_R"
          ''hl.dsp.exec_cmd("${getExe pkgs.quickshell} -p ${../shell/qml} ipc call hud toggle")''
          "Toggle status HUD"
          { release = true; }
        )
        (mkBind "SUPER + SEMICOLON"
          ''hl.dsp.exec_cmd("${getExe pkgs.quickshell} -p ${../shell/qml} ipc call settings toggle")''
          "Open settings"
          { }
        )
        (mkBind "SUPER + BACKSPACE"
          ''hl.dsp.exec_cmd("${getExe pkgs.quickshell} -p ${../shell/qml} ipc call session toggle")''
          "Power menu"
          { }
        )
        (mkBind "SUPER + SLASH" ''hl.dsp.exec_cmd("${passwordManager}")'' "Open password manager" { })
        (mkBind "SUPER + C" ''hl.dsp.send_shortcut({ mods = "CTRL", key = "Insert" })''
          "Copy (send Ctrl+Insert to focused window)"
          { }
        )
        (mkBind "SUPER + SHIFT + C"
          ''hl.dsp.exec_cmd("${terminal} --class=com.mitchellh.ghostty.floating -e ${calculator} --set 'autocalc on'")''
          "Open calculator"
          { }
        )
        (mkBind "XF86Calculator"
          ''hl.dsp.exec_cmd("${terminal} --class=com.mitchellh.ghostty.floating -e ${calculator} --set 'autocalc on'")''
          "Open calculator"
          { }
        )
        (mkBind "SUPER + D"
          ''hl.dsp.exec_cmd("${getExe pkgs.quickshell} -p ${../shell/qml} ipc call launcher toggle")''
          "Find applications"
          { }
        )
        (mkBind "SUPER + E" ''hl.dsp.exec_cmd("${email}")'' "Open email" { })
        (mkBind "SUPER + N" ''hl.dsp.exec_cmd("${terminal} -e ${editor}")'' "Open editor" { })
        (mkBind "SUPER + R" ''hl.dsp.exec_cmd("${terminal} -e lf")'' "Open file manager" { })
        (mkBind "SUPER + SHIFT + R" ''hl.dsp.exec_cmd("${terminal} -e btop")'' "Open system monitor" { })
        (mkBind "SUPER + S" ''hl.dsp.exec_cmd("${messenger}")'' "Open messenger" { })
        (mkBind "SUPER + V" ''hl.dsp.send_shortcut({ mods = "SHIFT", key = "Insert" })''
          "Paste (send Shift+Insert to focused window)"
          { }
        )
        (mkBind "SUPER + X" ''hl.dsp.send_shortcut({ mods = "CTRL", key = "X" })''
          "Send Ctrl+X to focused window"
          { }
        )
        (mkBind "SUPER + W" ''hl.dsp.exec_cmd("${browser} --new-window --ozone-platform=wayland")''
          "Open browser"
          { }
        )

        (mkBind "SUPER + Q" "hl.dsp.window.close()" "Close window" { })

        (mkBind "SUPER + ESCAPE" ''hl.dsp.exec_cmd("${getExe' pkgs.systemd "loginctl"} lock-session")''
          "Lock screen"
          { }
        )
        (mkBind "SUPER + SHIFT + ESCAPE" "hl.dsp.exit()" "Exit Hyprland" { })
        (mkBind "SUPER + CTRL + ESCAPE" ''hl.dsp.exec_cmd("reboot")'' "Reboot" { })
        (mkBind "SUPER + SHIFT + CTRL + ESCAPE" ''hl.dsp.exec_cmd("systemctl poweroff")'' "Power off" { })
        (mkBind "SUPER + I"
          ''hl.dsp.exec_cmd("${getExe pkgs.quickshell} -p ${../shell/qml} ipc call power toggleIdleInhibit")''
          "Toggle idle inhibit"
          { }
        )

        (mkBind "SUPER + T" "function() layout_dispatch.toggle_split() end"
          "Flip split or stack orientation"
          { }
        )
        (mkBind "SUPER + G" "function() layout_dispatch.toggle_group() end" "Toggle tab or stack group" { })
        # hl.config called outside config parsing applies immediately and
        # schedules the layout refresh.
        (mkBind "SUPER + A" ''
          function()
            floating_panes.tile("hy3")
          end
        '' "Switch to hy3 layout" { })
        (mkBind "SUPER + SHIFT + A" ''
          function()
            floating_panes.tile("scrolling")
          end
        '' "Switch to scrolling layout" { })
        (mkBind "SUPER + CTRL + A" ''
          function()
            floating_panes.tile("dwindle")
          end
        '' "Switch to dwindle layout" { })
        (mkBind "SUPER + ALT + A" "function() floating_panes.enable() end" "Switch to floating panes" { })
        (mkBind "SUPER + GRAVE" "function() layout_dispatch.cycle_stack(true) end" "Next window in stack"
          { }
        )
        (mkBind "SUPER + SHIFT + GRAVE" "function() layout_dispatch.cycle_stack(false) end"
          "Previous window in stack"
          { }
        )
        (mkBind "SUPER + BRACKETLEFT" ''function() layout_dispatch.neighbor_stack("l") end''
          "Pull into or pop out of left stack"
          { }
        )
        (mkBind "SUPER + BRACKETRIGHT" ''function() layout_dispatch.neighbor_stack("r") end''
          "Pull into or pop out of right stack"
          { }
        )
        (mkBind "SUPER + M" "function() layout_dispatch.maximize() end" "Toggle maximize" { })
        (mkBind "SUPER + SHIFT + F" "function() floating_panes.toggle_float() end" "Toggle floating" { })
        (mkBind "SUPER + F" ''hl.dsp.window.fullscreen({ mode = "fullscreen" })'' "Toggle fullscreen" { })

        (mkBind "SUPER + LEFT" ''function() layout_dispatch.move("l") end'' "Move window left" { })
        (mkBind "SUPER + DOWN" ''function() layout_dispatch.move("d") end'' "Move window down" { })
        (mkBind "SUPER + UP" ''function() layout_dispatch.move("u") end'' "Move window up" { })
        (mkBind "SUPER + RIGHT" ''function() layout_dispatch.move("r") end'' "Move window right" { })

        (mkBind "SUPER + H" ''function() layout_dispatch.move("l") end'' "Move window left" { })
        (mkBind "SUPER + J" ''function() layout_dispatch.move("d") end'' "Move window down" { })
        (mkBind "SUPER + K" ''function() layout_dispatch.move("u") end'' "Move window up" { })
        (mkBind "SUPER + L" ''function() layout_dispatch.move("r") end'' "Move window right" { })

        (mkBind "SUPER + SHIFT + LEFT" ''function() layout_dispatch.focus("l") end'' "Focus window left"
          { }
        )
        (mkBind "SUPER + SHIFT + DOWN" ''function() layout_dispatch.focus("d") end'' "Focus window down"
          { }
        )
        (mkBind "SUPER + SHIFT + UP" ''function() layout_dispatch.focus("u") end'' "Focus window up" { })
        (mkBind "SUPER + SHIFT + RIGHT" ''function() layout_dispatch.focus("r") end'' "Focus window right"
          { }
        )

        (mkBind "SUPER + SHIFT + H" ''function() layout_dispatch.focus("l") end'' "Focus window left" { })
        (mkBind "SUPER + SHIFT + J" ''function() layout_dispatch.focus("d") end'' "Focus window down" { })
        (mkBind "SUPER + SHIFT + K" ''function() layout_dispatch.focus("u") end'' "Focus window up" { })
        (mkBind "SUPER + SHIFT + L" ''function() layout_dispatch.focus("r") end'' "Focus window right" { })

        # Cycle like the Mac's Cmd+Tab, through the windows of this
        # workspace; a floating window comes up over the others.
        (mkBind "SUPER + TAB" "function() layout_dispatch.cycle(true) end" "Next window" { })
        (mkBind "SUPER + SHIFT + TAB" "function() layout_dispatch.cycle(false) end" "Previous window" { })

        (mkBind "SUPER + COMMA" ''hl.dsp.focus({ workspace = "-1" })'' "Previous workspace" { })
        (mkBind "SUPER + PERIOD" ''hl.dsp.focus({ workspace = "+1" })'' "Next workspace" { })

        (mkBind "SUPER + MINUS" "function() layout_dispatch.resize_x(-100) end" "Shrink window width" { })
        (mkBind "SUPER + EQUAL" "function() layout_dispatch.resize_x(100) end" "Grow window width" { })
        (mkBind "SUPER + SHIFT + MINUS" "hl.dsp.window.resize({ x = 0, y = -100, relative = true })"
          "Shrink window height"
          { }
        )
        (mkBind "SUPER + SHIFT + EQUAL" "hl.dsp.window.resize({ x = 0, y = 100, relative = true })"
          "Grow window height"
          { }
        )

        (mkBind "SUPER + mouse_down" ''hl.dsp.focus({ workspace = "e+1" })'' "Next open workspace" { })
        (mkBind "SUPER + mouse_up" ''hl.dsp.focus({ workspace = "e-1" })'' "Previous open workspace" { })

        (mkBind "SUPER + U" ''hl.dsp.workspace.toggle_special("magic")'' "Toggle special workspace" { })
        (mkBind "SUPER + SHIFT + U" ''hl.dsp.window.move({ workspace = "special:magic" })''
          "Move window to special workspace"
          { }
        )

        (mkBind "PRINT" ''hl.dsp.exec_cmd("${getExe pkgs.hyprshot} -m region")'' "Screenshot region" { })
        (mkBind "SHIFT + PRINT" ''hl.dsp.exec_cmd("${getExe pkgs.hyprshot} -m window")'' "Screenshot window"
          { }
        )
        (mkBind "CTRL + PRINT" ''hl.dsp.exec_cmd("${getExe pkgs.hyprshot} -m output")'' "Screenshot output"
          { }
        )
        (mkBind "SUPER + PRINT" ''hl.dsp.exec_cmd("${getExe pkgs.hyprpicker} -a")'' "Pick color" { })

        (mkBind "SUPER + SHIFT + V"
          ''hl.dsp.exec_cmd("${getExe pkgs.quickshell} -p ${../shell/qml} ipc call clipboard toggle")''
          "Clipboard history"
          { }
        )

        (mkBind "SUPER + mouse:272" "hl.dsp.window.drag()" "Move window" { mouse = true; })
        (mkBind "SUPER + mouse:273" "hl.dsp.window.resize()" "Resize window" { mouse = true; })

        (mkBind "XF86AudioRaiseVolume"
          ''hl.dsp.exec_cmd("${getExe pkgs.quickshell} -p ${../shell/qml} ipc call osd volumeUp")''
          "Volume up"
          {
            locked = true;
            repeating = true;
          }
        )
        (mkBind "XF86AudioLowerVolume"
          ''hl.dsp.exec_cmd("${getExe pkgs.quickshell} -p ${../shell/qml} ipc call osd volumeDown")''
          "Volume down"
          {
            locked = true;
            repeating = true;
          }
        )
        (mkBind "XF86AudioMute"
          ''hl.dsp.exec_cmd("${getExe pkgs.quickshell} -p ${../shell/qml} ipc call osd toggleMute")''
          "Mute"
          {
            locked = true;
            repeating = true;
          }
        )
        (mkBind "XF86AudioMicMute"
          ''hl.dsp.exec_cmd("${getExe pkgs.quickshell} -p ${../shell/qml} ipc call osd toggleMicMute")''
          "Mic mute"
          {
            locked = true;
            repeating = true;
          }
        )
        # The keys run Hex's own CLI rather than a portal global shortcut:
        # Hex names that shortcut after its key setting and version (once
        # hex:dictation, then anomaly.hex:dictation-ALT-space), and a renamed
        # id silently drops every press. The CLI drives the running
        # Hex over its socket, the same toggle the shortcut performs.
        (mkBind "End" ''hl.dsp.exec_cmd("${hexDictation}")'' "Start or stop dictation" { })
        # Caps Lock by keycode: caps:none leaves it no keysym to bind.
        (mkBind "code:66" ''hl.dsp.exec_cmd("${hexDictation}")'' "Start or stop dictation" { })
        (mkBind "XF86MonBrightnessUp"
          ''hl.dsp.exec_cmd("${getExe pkgs.quickshell} -p ${../shell/qml} ipc call osd brightnessUp")''
          "Brightness up"
          {
            locked = true;
            repeating = true;
          }
        )
        (mkBind "XF86MonBrightnessDown"
          ''hl.dsp.exec_cmd("${getExe pkgs.quickshell} -p ${../shell/qml} ipc call osd brightnessDown")''
          "Brightness down"
          {
            locked = true;
            repeating = true;
          }
        )

        (mkBind "XF86AudioNext" ''hl.dsp.exec_cmd("${getExe pkgs.playerctl} next")'' "Next track" {
          locked = true;
        })
        (mkBind "XF86AudioPause" ''hl.dsp.exec_cmd("${getExe pkgs.playerctl} play-pause")'' "Play/pause" {
          locked = true;
        })
        (mkBind "XF86AudioPlay" ''hl.dsp.exec_cmd("${getExe pkgs.playerctl} play-pause")'' "Play/pause" {
          locked = true;
        })
        (mkBind "XF86AudioPrev" ''hl.dsp.exec_cmd("${getExe pkgs.playerctl} previous")'' "Previous track" {
          locked = true;
        })
      ]
      ++ (
        range 1 9
        |> concatMap (
          i:
          let
            n = toString i;
          in
          [
            (mkBind "SUPER + ${n}" "hl.dsp.focus({ workspace = ${n} })" "Switch to workspace ${n}" { })
            (mkBind "SUPER + SHIFT + ${n}" "hl.dsp.window.move({ workspace = ${n} })"
              "Move window to workspace ${n}"
              { }
            )
          ]
        )
      )
      ++ [
        (mkBind "SUPER + 0" "hl.dsp.focus({ workspace = 10 })" "Switch to workspace 10" { })
        (mkBind "SUPER + SHIFT + 0" "hl.dsp.window.move({ workspace = 10 })" "Move window to workspace 10"
          { }
        )
      ]
      ++ optionals parasailEnabled [
        (mkBind "SUPER + ALT + P" ''hl.dsp.exec_cmd("${parasailToggle}")'' "Start or stop Parasail" { })
        (mkBind "SUPER + ALT + SHIFT + P" ''hl.dsp.exec_cmd("${parasailBin} ctl toggle-mode")''
          "Toggle Parasail Guide and Drive"
          { }
        )
        (mkBind "SUPER + ALT + SPACE" ''hl.dsp.exec_cmd("${parasailBin} ctl text-steer")''
          "Steer Parasail by text"
          { }
        )
        (mkBind "SUPER + ALT + ESCAPE" ''hl.dsp.exec_cmd("${parasailBin} ctl stop")'' "Stop Parasail" { })
      ];
    };
}
