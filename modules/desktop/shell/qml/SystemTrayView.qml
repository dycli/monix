pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Window
import Quickshell
import Quickshell.Services.SystemTray

Item {
    id: root

    property color foregroundColor: Style.foregroundColor
    property bool darkInk: false
    property bool revealActive: true
    property int revealBaseDelay: 0
    property int revealStepDelay: 55

    readonly property real itemSize: 16
    readonly property real itemGap: Style.barItemGap
    readonly property bool hasItems: trayRepeater.count > 0

    implicitWidth: trayRow.implicitWidth
    implicitHeight: Style.hudHeight
    width: implicitWidth
    height: implicitHeight
    visible: hasItems

    Row {
        id: trayRow

        anchors.verticalCenter: parent.verticalCenter
        spacing: root.itemGap

        Repeater {
            id: trayRepeater
            model: SystemTray.items

            delegate: MouseArea {
                id: trayItem

                required property int index
                required property SystemTrayItem modelData

                readonly property int revIndex: Math.max(0, trayRepeater.count - 1 - index)

                width: root.itemSize
                height: Style.hudHeight
                acceptedButtons: Qt.LeftButton | Qt.MiddleButton | Qt.RightButton
                cursorShape: Qt.PointingHandCursor

                onClicked: event => {
                    if (event.button === Qt.MiddleButton) {
                        modelData.secondaryActivate();
                    } else if (event.button === Qt.RightButton) {
                        if (modelData.hasMenu)
                            menu.open();
                    } else if (modelData.onlyMenu && modelData.hasMenu) {
                        menu.open();
                    } else {
                        modelData.activate();
                    }
                }

                onWheel: event => {
                    const horizontal = Math.abs(event.angleDelta.x) > Math.abs(event.angleDelta.y);
                    modelData.scroll(horizontal ? event.angleDelta.x : event.angleDelta.y,
                        horizontal);
                }

                QsMenuAnchor {
                    id: menu

                    menu: trayItem.modelData.menu
                    anchor {
                        item: trayItem
                        adjustment: PopupAdjustment.Slide
                        edges: Edges.Bottom | Edges.Left
                        gravity: Edges.Bottom | Edges.Right
                    }
                }

                GlyphReveal {
                    anchors.fill: parent
                    active: root.revealActive
                    startDelay: root.revealBaseDelay + trayItem.revIndex * root.revealStepDelay
                    duration: 140
                    seed: trayItem.index + 11
                    glyphColor: root.foregroundColor
                    glyphPixelSize: 12

                    Image {
                        id: icon

                        readonly property int devicePx: Math.max(16, Math.round(root.itemSize * (Screen.devicePixelRatio || 1)))

                        anchors.centerIn: parent
                        width: root.itemSize
                        height: root.itemSize
                        source: trayItem.modelData.icon
                        sourceSize: Qt.size(devicePx, devicePx)
                        fillMode: Image.PreserveAspectFit
                        asynchronous: true
                        smooth: true
                        mipmap: false
                        visible: status === Image.Ready
                        layer.enabled: true
                        layer.textureSize: Qt.size(devicePx, devicePx)
                        layer.smooth: false
                        layer.effect: MultiEffect {
                            saturation: -1
                            brightness: root.darkInk ? -0.86 : 0.0
                            contrast: root.darkInk ? 0.2 : 0.0
                            colorization: root.darkInk ? 0.0 : 1.0
                            colorizationColor: root.foregroundColor
                        }
                    }

                    Text {
                        anchors.centerIn: parent
                        color: root.foregroundColor
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.smallFontSize
                            weight: Style.fontWeight
                        }
                        renderType: Text.NativeRendering
                        text: {
                            const title = trayItem.modelData.title || trayItem.modelData.id || "?";
                            return title.slice(0, 1).toUpperCase();
                        }
                        visible: !icon.visible
                    }
                }
            }
        }
    }
}
