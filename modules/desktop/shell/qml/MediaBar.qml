pragma ComponentBehavior: Bound

import QtQuick

Item {
    id: root

    property color foregroundColor: Style.foregroundColor
    property bool revealActive: true
    property int revealBaseDelay: 0
    property int revealStepDelay: 48

    implicitWidth: controls.implicitWidth
    implicitHeight: Style.hudHeight
    width: implicitWidth
    height: implicitHeight

    Row {
        id: controls

        anchors.verticalCenter: parent.verticalCenter
        height: Style.hudHeight
        spacing: 2

        Repeater {
            model: ["previous", "toggle", "next"]

            delegate: Item {
                id: control

                required property int index
                required property string modelData

                readonly property int revIndex: Math.max(0, 2 - index)

                readonly property bool available: {
                    switch (modelData) {
                    case "previous": return MediaState.player?.canGoPrevious || false;
                    case "toggle": return MediaState.player?.canTogglePlaying || false;
                    default: return MediaState.player?.canGoNext || false;
                    }
                }
                readonly property string icon: {
                    switch (modelData) {
                    case "previous": return "󰒮";
                    case "toggle": return MediaState.player?.isPlaying ? "" : "";
                    default: return "󰒭";
                    }
                }

                function activate(): void {
                    switch (modelData) {
                    case "previous": MediaState.player.previous(); break;
                    case "toggle": MediaState.player.togglePlaying(); break;
                    default: MediaState.player.next();
                    }
                }

                width: available ? 20 : 0
                height: Style.hudHeight
                visible: available

                GlyphReveal {
                    anchors.fill: parent
                    active: root.revealActive
                    startDelay: root.revealBaseDelay + control.revIndex * root.revealStepDelay
                    duration: 130
                    seed: control.index + 23
                    glyphColor: root.foregroundColor
                    glyphPixelSize: 12

                    Text {
                        anchors.centerIn: parent
                        color: root.foregroundColor
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.iconFontSize
                            weight: Style.fontWeight
                        }
                        renderType: Text.NativeRendering
                        text: control.icon
                    }
                }

                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: control.activate()
                }
            }
        }
    }
}
