pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland

PanelWindow {
    id: root

    required property string screenName
    required property var targetScreen

    readonly property bool sleepAllowed: Quickshell.env("KESTREL_ALLOW_SLEEP") === "true"
    readonly property bool shown: BarModeService.isOpen("session", screenName)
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
    implicitWidth: 210
    implicitHeight: actions.length * 34 + 16
    screen: targetScreen
    visible: shown || anim > 0.001

    anchors {
        top: true
        right: true
    }
    margins {
        top: Style.popoutTopMargin
        right: Style.popoutRightMargin
    }
    exclusiveZone: 0

    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "kestrel:popout"
    WlrLayershell.keyboardFocus: root.shown
        ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

    Behavior on anim {
        NumberAnimation {
            duration: root.shown ? 200 : 140
            easing.type: root.shown ? Easing.OutCubic : Easing.InCubic
        }
    }

    onShownChanged: {
        if (shown) {
            selectedIndex = 0;
            focusTimer.start();
        }
    }

    Timer {
        id: focusTimer

        interval: 0
        onTriggered: keyHost.forceActiveFocus()
    }

    HyprlandFocusGrab {
        active: root.shown
        windows: [root]
        onCleared: BarModeService.closeIf("session")
    }

    Shortcut {
        enabled: root.shown
        context: Qt.ApplicationShortcut
        sequence: "Escape"
        onActivated: BarModeService.closeIf("session")
    }

    Item {
        id: keyHost

        anchors.fill: parent
        focus: root.shown
        opacity: root.anim
        scale: 0.96 + 0.04 * root.anim
        transformOrigin: Item.TopRight
        transform: Translate {
            y: (1 - root.anim) * -8
        }

        Keys.onPressed: event => {
            if (event.isAutoRepeat)
                return;
            if (event.key === Qt.Key_Down) {
                root.selectedIndex = (root.selectedIndex + 1) % root.actions.length;
                event.accepted = true;
                return;
            }
            if (event.key === Qt.Key_Up) {
                root.selectedIndex = (root.selectedIndex - 1 + root.actions.length) % root.actions.length;
                event.accepted = true;
                return;
            }
            if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                if (root.actions.length > 0)
                    root.runAction(root.actions[root.selectedIndex].key);
                event.accepted = true;
                return;
            }
            if (event.modifiers !== Qt.NoModifier)
                return;
            switch (event.key) {
            case Qt.Key_L: root.runAction("lock"); break;
            case Qt.Key_S: if (!root.sleepAllowed) return; root.runAction("suspend"); break;
            case Qt.Key_H: if (!root.sleepAllowed) return; root.runAction("hibernate"); break;
            case Qt.Key_X: root.runAction("logout"); break;
            case Qt.Key_R: root.runAction("reboot"); break;
            case Qt.Key_P: root.runAction("poweroff"); break;
            default: return;
            }
            event.accepted = true;
        }

        PopupSurface {
            Column {
                anchors {
                    fill: parent
                    margins: 8
                }
                spacing: 2

                Repeater {
                    model: root.actions

                    delegate: Rectangle {
                        id: actionRow

                        required property int index
                        required property var modelData

                        width: parent.width
                        height: 32
                        radius: 6
                        color: index === root.selectedIndex
                            ? Qt.rgba(1, 1, 1, 0.12) : "transparent"

                        Text {
                            id: iconText

                            anchors {
                                left: parent.left
                                leftMargin: 10
                                verticalCenter: parent.verticalCenter
                            }
                            width: 18
                            horizontalAlignment: Text.AlignHCenter
                            color: Style.foregroundColor
                            font {
                                family: Style.fontFamily
                                pixelSize: Style.iconFontSize
                                weight: Style.fontWeight
                            }
                            renderType: Text.NativeRendering
                            text: actionRow.modelData.icon
                        }

                        DecodeText {
                            anchors {
                                left: iconText.right
                                leftMargin: 10
                                right: shortcutBadge.left
                                rightMargin: 8
                                verticalCenter: parent.verticalCenter
                            }
                            active: root.shown
                            duration: 210
                            startDelay: actionRow.index * 18
                            color: Style.foregroundColor
                            font {
                                family: Style.fontFamily
                                pixelSize: Style.panelFontSize
                                weight: Style.fontWeight
                            }
                            targetText: actionRow.modelData.label
                        }

                        DecodeText {
                            id: shortcutBadge

                            anchors {
                                right: parent.right
                                rightMargin: 10
                                verticalCenter: parent.verticalCenter
                            }
                            active: root.shown
                            duration: 160
                            startDelay: actionRow.index * 18 + 30
                            color: Style.panelMutedColor
                            font {
                                family: Style.fontFamily
                                pixelSize: Style.smallFontSize
                                weight: Style.fontWeight
                            }
                            targetText: actionRow.modelData.shortcut
                        }

                        MouseArea {
                            anchors.fill: parent
                            cursorShape: Qt.PointingHandCursor
                            hoverEnabled: true
                            onEntered: root.selectedIndex = actionRow.index
                            onClicked: root.runAction(actionRow.modelData.key)
                        }
                    }
                }
            }
        }
    }
}
