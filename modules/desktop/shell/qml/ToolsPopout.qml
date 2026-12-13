pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland

PanelWindow {
    id: root

    required property Item anchorItem
    required property string screenName

    property int popupLeft: 0

    readonly property var anchorWindow: anchorItem ? anchorItem.QsWindow.window : null

    function closeAndLaunch(command: var): void {
        BarModeService.closeIf("tools");
        LauncherService.launchCommand(command, "normal", "", "");
    }

    color: "transparent"
    implicitWidth: 250
    implicitHeight: menu.implicitHeight + 10
    screen: anchorWindow ? anchorWindow.screen : null
    visible: BarModeService.isOpen("tools", screenName)

    anchors {
        top: true
        left: true
    }
    margins {
        left: popupLeft
        top: Style.popupGap
    }
    exclusiveZone: 0

    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "kestrel:popout"
    WlrLayershell.keyboardFocus: root.visible
        ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

    onVisibleChanged: {
        if (visible) {
            if (anchorWindow)
                popupLeft = Math.round(anchorWindow.itemPosition(anchorItem).x);
        } else if (BarModeService.isOpen("tools", screenName)) {
            BarModeService.closeIf("tools");
        }
    }

    Shortcut {
        enabled: root.visible
        sequence: "Escape"
        onActivated: BarModeService.closeIf("tools")
    }

    HyprlandFocusGrab {
        active: root.visible
        windows: root.anchorWindow ? [root, root.anchorWindow] : [root]
        onCleared: BarModeService.closeIf("tools")
    }

    PopupSurface {
        Column {
            id: menu

            anchors {
                left: parent.left
                right: parent.right
                top: parent.top
                margins: 5
            }
            spacing: 2

            MenuItem {
                width: parent.width
                label: "Calculator"
                onActivated: root.closeAndLaunch([
                    Quickshell.env("KESTREL_TERMINAL"),
                    "--class=com.mitchellh.ghostty.floating",
                    "-e",
                    "qalc",
                    "--set",
                    "autocalc on"
                ])
            }

            MenuItem {
                width: parent.width
                label: "Color Picker"
                onActivated: root.closeAndLaunch([
                    Quickshell.env("KESTREL_COLOR_PICKER"), "-a"
                ])
            }

            MenuItem {
                width: parent.width
                label: "Screenshot"
                onActivated: root.closeAndLaunch([
                    Quickshell.env("KESTREL_SCREENSHOT"), "-m", "region"
                ])
            }

            MenuItem {
                width: parent.width
                label: "System Monitor"
                onActivated: root.closeAndLaunch([
                    Quickshell.env("KESTREL_TERMINAL"),
                    "-e",
                    Quickshell.env("KESTREL_SYSTEM_MONITOR")
                ])
            }
        }
    }
}
