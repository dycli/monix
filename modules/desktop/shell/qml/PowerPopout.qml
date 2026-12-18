pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland

// Barless horizontal top-right power strip matching HudBar:
// zero background, adaptive titlebar/sky ink, right-to-left glyph wave,
// and instant single-key shortcuts (L/S/H/X/R/P, Left/Right, Enter, Esc).
PanelWindow {
    id: root

    required property string screenName
    required property var targetScreen

    readonly property bool sleepAllowed: Quickshell.env("KESTREL_ALLOW_SLEEP") === "true"
    readonly property bool shown: BarModeService.isOpen("session", screenName)
    readonly property bool pinnedIdle: PowerService.idleInhibited
    readonly property var actions: {
        const list = [
            { "key": "lock", "shortcut": "L", "icon": "", "label": "Lock" }
        ];
        if (sleepAllowed) {
            list.push(
                { "key": "suspend", "shortcut": "S", "icon": "󰤄", "label": "Suspend" },
                { "key": "hibernate", "shortcut": "H", "icon": "", "label": "Hibernate" }
            );
        }
        list.push(
            { "key": "logout", "shortcut": "X", "icon": "󰍃", "label": "Logout" },
            { "key": "reboot", "shortcut": "R", "icon": "󰜉", "label": "Reboot" },
            { "key": "poweroff", "shortcut": "P", "icon": "", "label": "Power off" }
        );
        return list;
    }

    property int selectedIndex: 0
    property real anim: shown ? 1 : 0

    readonly property var activeMonitor: {
        const monitors = Hyprland.monitors?.values || [];
        return monitors.find(candidate => candidate.name === screenName) || null;
    }
    readonly property var activeWorkspace: activeMonitor?.activeWorkspace || null
    readonly property bool onTitlebar: {
        if (!activeWorkspace || !activeMonitor)
            return false;
        const wins = activeWorkspace.toplevels?.values || [];
        if (wins.length === 0)
            return false;

        const monX = activeMonitor.x;
        const monY = activeMonitor.y;
        const scale = (activeMonitor.scale && activeMonitor.scale > 0) ? activeMonitor.scale : 1;
        const transform = activeMonitor.lastIpcObject?.transform || 0;
        const rotated = transform === 1 || transform === 3 || transform === 5 || transform === 7;
        const monW = Math.round((rotated ? activeMonitor.height : activeMonitor.width) / scale);
        const sampleX = monX + monW - Style.hudRightMargin - 10;
        const sampleY = monY + Style.hudTopMargin + Math.floor(Style.hudHeight / 2);

        let hasHit = false;
        for (let i = 0; i < wins.length; i++) {
            const obj = wins[i].lastIpcObject;
            if (!obj || !obj.at || !obj.size) {
                if (!activeWorkspace.hasFullscreen)
                    hasHit = true;
                continue;
            }
            if (obj.hidden === true || obj.mapped === false || (obj.class || "") === "")
                continue;
            if (obj.fullscreen === 2 || obj.fullscreenClient === 2)
                return false;
            const barLeft = obj.at[0] - 2;
            const barRight = obj.at[0] + obj.size[0] + 2;
            const barTop = obj.at[1] - Style.hudHeight - 2;
            const barBottom = obj.at[1];
            if (barLeft <= sampleX && barRight >= sampleX
                && barTop <= sampleY && barBottom >= sampleY) {
                hasHit = true;
            }
        }
        return hasHit;
    }

    property color fgColor: onTitlebar
        ? Style.titlebarForegroundColor : Style.foregroundColor
    property color mutedColor: onTitlebar
        ? Style.titlebarMutedColor : Style.inactiveWorkspaceColor

    function runAction(key: string): void {
        switch (key) {
        case "lock": SessionService.lock(); break;
        case "suspend": SessionService.suspend(); break;
        case "hibernate": SessionService.hibernate(); break;
        case "logout": SessionService.logout(); break;
        case "reboot": SessionService.reboot(); break;
        case "poweroff": SessionService.powerOff(); break;
        }
    }

    color: "transparent"
    implicitWidth: Math.max(1, Math.ceil(actionRow.implicitWidth) + (pinnedIdle ? 16 : 0) + 12)
    implicitHeight: Style.hudHeight
    screen: targetScreen
    visible: shown || anim > 0.001

    anchors {
        top: true
        right: true
    }
    margins {
        top: Style.hudTopMargin
        right: Style.hudRightMargin
    }
    exclusiveZone: 0

    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "kestrel:hud"
    WlrLayershell.keyboardFocus: root.shown
        ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None

    Behavior on anim {
        NumberAnimation {
            duration: root.shown ? 0 : 100
            easing.type: Easing.InCubic
        }
    }

    Behavior on fgColor {
        ColorAnimation { duration: 140 }
    }
    Behavior on mutedColor {
        ColorAnimation { duration: 140 }
    }

    onShownChanged: {
        if (shown) {
            selectedIndex = 0;
            Hyprland.refreshToplevels();
            keyHost.forceActiveFocus();
        }
    }

    HyprlandFocusGrab {
        active: root.shown
        windows: [root]
        onCleared: BarModeService.closeIf("session")
    }

    // ApplicationShortcut handlers fire synchronously the moment shown becomes
    // true, without waiting for focus timers or glyph decode animations.
    Shortcut { enabled: root.shown; context: Qt.ApplicationShortcut; sequence: "Escape"; onActivated: BarModeService.closeIf("session") }
    Shortcut { enabled: root.shown; context: Qt.ApplicationShortcut; sequence: "L"; onActivated: root.runAction("lock") }
    Shortcut { enabled: root.shown && root.sleepAllowed; context: Qt.ApplicationShortcut; sequence: "S"; onActivated: root.runAction("suspend") }
    Shortcut { enabled: root.shown && root.sleepAllowed; context: Qt.ApplicationShortcut; sequence: "H"; onActivated: root.runAction("hibernate") }
    Shortcut { enabled: root.shown; context: Qt.ApplicationShortcut; sequence: "X"; onActivated: root.runAction("logout") }
    Shortcut { enabled: root.shown; context: Qt.ApplicationShortcut; sequence: "R"; onActivated: root.runAction("reboot") }
    Shortcut { enabled: root.shown; context: Qt.ApplicationShortcut; sequence: "P"; onActivated: root.runAction("poweroff") }
    Shortcut { enabled: root.shown; context: Qt.ApplicationShortcut; sequence: "Left"; onActivated: root.selectedIndex = (root.selectedIndex - 1 + root.actions.length) % root.actions.length }
    Shortcut { enabled: root.shown; context: Qt.ApplicationShortcut; sequence: "Right"; onActivated: root.selectedIndex = (root.selectedIndex + 1) % root.actions.length }
    Shortcut {
        enabled: root.shown
        context: Qt.ApplicationShortcut
        sequence: "Return"
        onActivated: if (root.actions.length > 0) root.runAction(root.actions[root.selectedIndex].key)
    }
    Shortcut {
        enabled: root.shown
        context: Qt.ApplicationShortcut
        sequence: "Enter"
        onActivated: if (root.actions.length > 0) root.runAction(root.actions[root.selectedIndex].key)
    }

    Item {
        id: keyHost

        anchors {
            top: parent.top
            bottom: parent.bottom
            left: parent.left
            right: parent.right
            rightMargin: root.pinnedIdle ? 16 : 0
        }
        focus: root.shown
        opacity: root.anim

        Row {
            id: actionRow

            anchors {
                right: parent.right
                verticalCenter: parent.verticalCenter
            }
            height: Style.hudHeight
            spacing: 16

            Repeater {
                model: root.actions

                delegate: Item {
                    id: actionItem

                    required property int index
                    required property var modelData

                    readonly property int revIndex: Math.max(0, root.actions.length - 1 - index)
                    readonly property bool selected: index === root.selectedIndex

                    anchors.verticalCenter: parent.verticalCenter
                    implicitWidth: itemRow.implicitWidth
                    implicitHeight: Style.hudHeight

                    Row {
                        id: itemRow

                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 5

                        GlyphReveal {
                            anchors.verticalCenter: parent.verticalCenter
                            width: 14
                            height: Style.hudHeight
                            active: root.shown
                            startDelay: actionItem.revIndex * 55 + 35
                            duration: 140
                            seed: actionItem.index * 7 + 5
                            glyphColor: actionItem.selected ? root.fgColor : root.mutedColor

                            Text {
                                anchors.centerIn: parent
                                color: actionItem.selected ? root.fgColor : root.mutedColor
                                font {
                                    family: Style.fontFamily
                                    pixelSize: Style.iconFontSize
                                    weight: Style.fontWeight
                                }
                                renderType: Text.NativeRendering
                                text: actionItem.modelData.icon
                            }
                        }

                        DecodeText {
                            anchors.verticalCenter: parent.verticalCenter
                            height: Style.hudHeight
                            verticalAlignment: Text.AlignVCenter
                            active: root.shown
                            startDelay: actionItem.revIndex * 55
                            duration: 180
                            color: actionItem.selected ? root.fgColor : root.mutedColor
                            font {
                                family: Style.fontFamily
                                pixelSize: Style.textFontSize
                                weight: Style.fontWeight
                            }
                            targetText: actionItem.modelData.label
                        }
                    }

                    Rectangle {
                        anchors {
                            left: parent.left
                            right: parent.right
                            bottom: parent.bottom
                            bottomMargin: 2
                        }
                        height: 1
                        color: root.fgColor
                        visible: actionItem.selected
                    }

                    MouseArea {
                        anchors.fill: parent
                        anchors.leftMargin: -4
                        anchors.rightMargin: -4
                        cursorShape: Qt.PointingHandCursor
                        hoverEnabled: true
                        onEntered: root.selectedIndex = actionItem.index
                        onClicked: root.runAction(actionItem.modelData.key)
                    }
                }
            }
        }
    }
}
