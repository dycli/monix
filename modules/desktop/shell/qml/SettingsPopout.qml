pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland

PanelWindow {
    id: root

    required property string screenName
    required property var targetScreen

    readonly property bool shown: BarModeService.isOpen("settings", screenName)
    property real anim: shown ? 1 : 0

    readonly property real screenHeight: targetScreen ? targetScreen.height : 692
    readonly property real maximumHeight: Math.max(320,
        screenHeight - Style.popoutTopMargin - Style.popupGap)
    readonly property var sections: {
        const available = [];
        if (NetworkState.available
                && (NetworkState.wiredDevice !== null || NetworkState.wifiDevice !== null))
            available.push({ "key": "network", "icon": "󰖩", "label": "Network" });
        if (BluetoothState.available)
            available.push({ "key": "bluetooth", "icon": "󰂯", "label": "Bluetooth" });
        available.push(
            { "key": "sound", "icon": "", "label": "Sound" },
            { "key": "display", "icon": "󰍹", "label": "Display" },
            { "key": "input", "icon": "󰌌", "label": "Input" },
            { "key": "power", "icon": "󰐥", "label": "Power" }
        );
        return available;
    }

    function ensureSection(): void {
        if (!sections.some(section => section.key === BarModeService.settingsSection))
            BarModeService.settingsSection = sections.length > 0 ? sections[0].key : "sound";
    }

    color: "transparent"
    implicitWidth: 512
    implicitHeight: Math.min(680, maximumHeight)
    screen: targetScreen
    visible: shown || anim > 0.001

    anchors {
        top: true
        right: true
    }
    margins.top: Style.popoutTopMargin
    margins.right: Style.popoutRightMargin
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
        if (shown)
            ensureSection();
    }

    onSectionsChanged: ensureSection()

    Shortcut {
        enabled: root.shown
        sequence: "Escape"
        onActivated: BarModeService.closeIf("settings")
    }

    HyprlandFocusGrab {
        active: root.shown
        windows: [root]
        onCleared: BarModeService.closeIf("settings")
    }

    Item {
        anchors.fill: parent
        opacity: root.anim
        scale: 0.97 + 0.03 * root.anim
        transformOrigin: Item.TopRight
        transform: Translate {
            y: (1 - root.anim) * -8
        }

        PopupSurface {
        Item {
            anchors {
                fill: parent
                margins: 18
            }

            Item {
                id: header

                anchors {
                    left: parent.left
                    right: parent.right
                    top: parent.top
                }
                height: 30

                DecodeText {
                    anchors {
                        left: parent.left
                        verticalCenter: parent.verticalCenter
                    }
                    active: root.shown
                    duration: 200
                    color: Style.foregroundColor
                    font {
                        family: Style.fontFamily
                        pixelSize: Style.panelTitleFontSize
                        weight: Style.fontWeight
                    }
                    targetText: "Settings"
                }

                Text {
                    anchors {
                        right: parent.right
                        verticalCenter: parent.verticalCenter
                    }
                    color: Style.panelMutedColor
                    font {
                        family: Style.fontFamily
                        pixelSize: 14
                        weight: Style.fontWeight
                    }
                    text: "×"

                    MouseArea {
                        anchors.fill: parent
                        anchors.margins: -8
                        cursorShape: Qt.PointingHandCursor
                        onClicked: BarModeService.closeIf("settings")
                    }
                }
            }

            Item {
                anchors {
                    left: parent.left
                    right: parent.right
                    top: header.bottom
                    topMargin: 10
                    bottom: parent.bottom
                }

                Item {
                    id: navigation

                    anchors {
                        left: parent.left
                        top: parent.top
                        bottom: parent.bottom
                    }
                    width: 130

                    Column {
                        width: parent.width
                        spacing: 4

                        Repeater {
                            model: root.sections

                            SettingsChoiceButton {
                                required property var modelData

                                width: navigation.width
                                active: BarModeService.settingsSection === modelData.key
                                icon: modelData.icon
                                label: modelData.label
                                onActivated: BarModeService.settingsSection = modelData.key
                            }
                        }
                    }
                }

                Rectangle {
                    id: navigationDivider

                    anchors {
                        left: navigation.right
                        leftMargin: 14
                        top: parent.top
                        bottom: parent.bottom
                    }
                    width: 1
                    color: Style.panelBorderColor
                }

                Flickable {
                    id: pageScroll

                    anchors {
                        left: navigationDivider.right
                        leftMargin: 18
                        right: parent.right
                        top: parent.top
                        bottom: parent.bottom
                    }
                    boundsBehavior: Flickable.StopAtBounds
                    clip: true
                    contentWidth: width
                    contentHeight: pageLoader.height

                    Loader {
                        id: pageLoader

                        width: pageScroll.width
                        height: item ? item.implicitHeight : 0
                        onSourceComponentChanged: pageScroll.contentY = 0
                        sourceComponent: {
                            switch (BarModeService.settingsSection) {
                            case "network": return networkPage;
                            case "bluetooth": return bluetoothPage;
                            case "sound": return soundPage;
                            case "display": return displayPage;
                            case "input": return inputPage;
                            case "power": return powerPage;
                            default: return soundPage;
                            }
                        }
                    }
                }
            }
        }
        }
    }

    Component {
        id: networkPage

        SettingsNetworkSection {
            width: pageLoader.width
            panelVisible: root.shown && BarModeService.settingsSection === "network"
        }
    }

    Component {
        id: bluetoothPage

        SettingsBluetoothSection {
            width: pageLoader.width
            panelVisible: root.shown && BarModeService.settingsSection === "bluetooth"
        }
    }

    Component {
        id: soundPage

        SettingsAudioSection {
            width: pageLoader.width
        }
    }

    Component {
        id: displayPage

        SettingsDisplaySection {
            width: pageLoader.width
            panelVisible: root.shown && BarModeService.settingsSection === "display"
        }
    }

    Component {
        id: inputPage

        SettingsInputSection {
            width: pageLoader.width
        }
    }

    Component {
        id: powerPage

        SettingsPowerSection {
            width: pageLoader.width
        }
    }
}
