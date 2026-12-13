pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland

PanelWindow {
    id: root

    required property Item anchorItem
    required property string screenName

    readonly property var anchorWindow: anchorItem ? anchorItem.QsWindow.window : null
    readonly property real screenHeight: anchorWindow && anchorWindow.screen
        ? anchorWindow.screen.height : 692
    readonly property real maximumHeight: Math.max(320,
        screenHeight - Style.barHeight - Style.popupGap)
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
    screen: anchorWindow ? anchorWindow.screen : null
    visible: BarModeService.isOpen("settings", screenName)

    anchors {
        top: true
        right: true
    }
    margins.top: Style.popupGap
    margins.right: 4
    exclusiveZone: 0

    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "kestrel:popout"
    WlrLayershell.keyboardFocus: root.visible
        ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

    onVisibleChanged: {
        if (visible)
            ensureSection();
        else if (BarModeService.isOpen("settings", screenName))
            BarModeService.closeIf("settings");
    }

    onSectionsChanged: ensureSection()

    Shortcut {
        enabled: root.visible
        sequence: "Escape"
        onActivated: BarModeService.closeIf("settings")
    }

    HyprlandFocusGrab {
        active: root.visible
        windows: root.anchorWindow ? [root, root.anchorWindow] : [root]
        onCleared: BarModeService.closeIf("settings")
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

                Text {
                    anchors {
                        left: parent.left
                        verticalCenter: parent.verticalCenter
                    }
                    color: Style.foregroundColor
                    font {
                        family: Style.fontFamily
                        pixelSize: Style.panelTitleFontSize
                        weight: Style.fontWeight
                    }
                    renderType: Text.NativeRendering
                    text: "Settings"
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

    Component {
        id: networkPage

        SettingsNetworkSection {
            width: pageLoader.width
            panelVisible: root.visible && BarModeService.settingsSection === "network"
        }
    }

    Component {
        id: bluetoothPage

        SettingsBluetoothSection {
            width: pageLoader.width
            panelVisible: root.visible && BarModeService.settingsSection === "bluetooth"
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
            panelVisible: root.visible && BarModeService.settingsSection === "display"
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
