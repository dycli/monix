//@ pragma AppId org.kestrel.shell
//@ pragma Env QT_WAYLAND_DISABLE_WINDOWDECORATION=1
//@ pragma UseQApplication

import Quickshell
import Quickshell.Io
import QtQuick

ShellRoot {
    Component.onCompleted: {
        DisplayState.refresh();
        InputState.applyNow();
        PowerSettingsState.applyAutomaticProfile();
    }

    HudBar {}

    Variants {
        model: Quickshell.screens

        delegate: Scope {
            required property var modelData

            FindPopout {
                screenName: modelData.name
                targetScreen: modelData
            }

            PowerPopout {
                screenName: modelData.name
                targetScreen: modelData
            }

            ClipboardPopout {
                screenName: modelData.name
                targetScreen: modelData
            }

            SettingsPopout {
                screenName: modelData.name
                targetScreen: modelData
            }
        }
    }

    ParasailOverlay {}

    IpcHandler {
        target: "hud"

        function toggle(): void {
            BarModeService.toggleHud(OsdService.focusedScreenName);
        }

        function show(): void {
            BarModeService.showHud(OsdService.focusedScreenName);
        }

        function hide(): void {
            BarModeService.closeIf("hud");
        }
    }

    IpcHandler {
        target: "power"

        function toggleIdleInhibit(): void {
            PowerService.toggleIdleInhibit();
            OsdService.showIdleInhibit();
        }

        function idleInhibited(): bool {
            return PowerService.idleInhibited;
        }
    }

    IpcHandler {
        target: "osd"

        function volumeUp(): void { OsdService.volumeUp(); }
        function volumeDown(): void { OsdService.volumeDown(); }
        function toggleMute(): void { OsdService.toggleMute(); }
        function toggleMicMute(): void { OsdService.toggleMicMute(); }
        function brightnessUp(): void { OsdService.brightnessUp(); }
        function brightnessDown(): void { OsdService.brightnessDown(); }
    }

    IpcHandler {
        target: "launcher"

        function toggle(): void {
            BarModeService.toggle("find", OsdService.focusedScreenName);
        }
    }

    IpcHandler {
        target: "session"

        function toggle(): void {
            BarModeService.toggle("session", OsdService.focusedScreenName);
        }
    }

    IpcHandler {
        target: "clipboard"

        function toggle(): void {
            BarModeService.toggle("clipboard", OsdService.focusedScreenName);
        }
    }

    IpcHandler {
        target: "settings"

        function toggle(): void {
            BarModeService.toggle("settings", OsdService.focusedScreenName);
        }
    }

    IpcHandler {
        target: "parasail"

        function connect(): void {
            ParasailState.connectNow();
        }

        function openSteerPrompt(): void {
            ParasailState.openSteerPrompt();
        }
    }
}
