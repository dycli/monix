pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland

PanelWindow {
    id: root

    required property string screenName
    required property var targetScreen

    property int selectedIndex: 0
    readonly property bool shown: BarModeService.isOpen("find", screenName)
    property real anim: shown ? 1 : 0

    readonly property bool searching: search.text.trim().length > 0
    readonly property var results: searching
        ? LauncherService.results(search.text, 30) : LauncherService.recent(12)

    function moveSelection(offset: int): void {
        if (results.length === 0)
            return;
        selectedIndex = (selectedIndex + offset + results.length) % results.length;
        entries.positionViewAtIndex(selectedIndex, ListView.Contain);
    }

    function launchSelected(): void {
        if (results.length > 0)
            LauncherService.launch(results[selectedIndex]);
    }

    color: "transparent"
    implicitWidth: 270
    implicitHeight: 330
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

    onResultsChanged: selectedIndex = Math.min(selectedIndex,
        Math.max(0, results.length - 1))
    onShownChanged: {
        if (shown) {
            search.text = "";
            selectedIndex = 0;
            focusTimer.start();
        }
    }

    HyprlandFocusGrab {
        active: root.shown
        windows: [root]
        onCleared: BarModeService.closeIf("find")
    }

    Timer {
        id: focusTimer

        interval: 0
        onTriggered: search.forceActiveFocus()
    }

    Shortcut {
        enabled: root.shown
        context: Qt.ApplicationShortcut
        sequence: "Escape"
        onActivated: BarModeService.closeIf("find")
    }

    Item {
        anchors.fill: parent
        opacity: root.anim
        scale: 0.96 + 0.04 * root.anim
        transformOrigin: Item.TopRight
        transform: Translate {
            y: (1 - root.anim) * -8
        }

        PopupSurface {
            Column {
                anchors {
                    fill: parent
                    margins: 8
                }
                spacing: 6

                Item {
                    width: parent.width
                    height: 30

                    DecodeText {
                        anchors {
                            left: parent.left
                            leftMargin: 4
                            verticalCenter: parent.verticalCenter
                        }
                        active: root.shown
                        duration: 180
                        color: Style.panelMutedColor
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.panelFontSize
                            weight: Style.fontWeight
                        }
                        targetText: "Launch"
                        visible: search.text.length === 0
                    }

                    TextInput {
                        id: search

                        anchors {
                            fill: parent
                            leftMargin: 4
                            rightMargin: 4
                        }
                        color: Style.foregroundColor
                        clip: true
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.panelFontSize
                            weight: Style.fontWeight
                        }
                        selectionColor: Style.foregroundColor
                        selectedTextColor: "#000000"
                        verticalAlignment: TextInput.AlignVCenter
                        onTextChanged: root.selectedIndex = 0

                        Keys.onPressed: event => {
                            if (event.key === Qt.Key_Down) {
                                root.moveSelection(1);
                                event.accepted = true;
                            } else if (event.key === Qt.Key_Up) {
                                root.moveSelection(-1);
                                event.accepted = true;
                            } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                                root.launchSelected();
                                event.accepted = true;
                            }
                        }
                    }

                    Rectangle {
                        anchors {
                            left: parent.left
                            right: parent.right
                            bottom: parent.bottom
                        }
                        height: 1
                        color: Style.panelBorderColor
                    }
                }

                ListView {
                    id: entries

                    width: parent.width
                    height: parent.height - 36
                    clip: true
                    spacing: 2
                    model: root.results

                    delegate: Rectangle {
                        id: resultRow

                        required property int index
                        required property var modelData

                        width: ListView.view.width
                        height: 30
                        radius: 6
                        color: index === root.selectedIndex
                            ? Qt.rgba(1, 1, 1, 0.12) : "transparent"

                        Text {
                            anchors {
                                left: parent.left
                                leftMargin: 10
                                right: parent.right
                                rightMargin: 10
                                verticalCenter: parent.verticalCenter
                            }
                            color: Style.foregroundColor
                            elide: Text.ElideRight
                            font {
                                family: Style.fontFamily
                                pixelSize: Style.panelFontSize
                                weight: Style.fontWeight
                            }
                            renderType: Text.NativeRendering
                            text: resultRow.modelData.name
                        }

                        MouseArea {
                            anchors.fill: parent
                            acceptedButtons: Qt.LeftButton | Qt.MiddleButton | Qt.RightButton
                            cursorShape: Qt.PointingHandCursor
                            hoverEnabled: true
                            onEntered: root.selectedIndex = resultRow.index
                            onClicked: event => {
                                const mode = event.button === Qt.RightButton
                                    ? "floating" : (event.button === Qt.MiddleButton
                                        ? "workspace" : "normal");
                                LauncherService.launch(resultRow.modelData, mode);
                            }
                        }
                    }

                    Text {
                        anchors.centerIn: parent
                        color: Style.panelMutedColor
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.panelFontSize
                            weight: Style.fontWeight
                        }
                        renderType: Text.NativeRendering
                        text: root.searching ? "No applications" : "No recent applications"
                        visible: root.results.length === 0
                    }
                }
            }
        }
    }
}
