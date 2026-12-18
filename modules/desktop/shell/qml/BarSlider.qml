pragma ComponentBehavior: Bound

import QtQuick

Item {
    id: root

    signal moved(real value)
    signal iconActivated
    signal secondaryActivated

    property string icon: ""
    property real value: 0
    property bool available: true
    property bool iconAvailable: available
    property bool iconLeftAligned: false
    property color foregroundColor: Style.foregroundColor
    property color trackColor: Style.inactiveWorkspaceColor

    implicitWidth: 82
    implicitHeight: Style.hudHeight

    Item {
        id: iconSlot

        anchors {
            left: parent.left
            top: parent.top
            bottom: parent.bottom
        }
        width: 16

        Text {
            id: iconItem

            anchors.fill: parent
            color: root.foregroundColor
            font {
                family: Style.fontFamily
                pixelSize: Style.iconFontSize
                weight: Style.fontWeight
            }
            renderType: Text.NativeRendering
            text: root.icon
            opacity: root.iconAvailable ? 1 : 0.45
            horizontalAlignment: root.iconLeftAligned ? Text.AlignLeft : Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
        }

        MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            enabled: root.iconAvailable
            onClicked: root.iconActivated()
        }
    }

    Item {
        id: track

        anchors {
            left: iconSlot.right
            leftMargin: 6
            right: parent.right
            top: parent.top
            bottom: parent.bottom
        }
        opacity: root.available ? 1 : 0.45

        Rectangle {
            anchors {
                left: parent.left
                right: parent.right
                verticalCenter: parent.verticalCenter
            }
            height: 2
            color: root.trackColor
            opacity: 0.45

            Rectangle {
                width: parent.width * Math.max(0, Math.min(1, root.value))
                height: parent.height
                color: root.foregroundColor
            }
        }

        Rectangle {
            id: handle

            x: Math.round(Math.max(0, Math.min(1, root.value)) * (parent.width - width))
            anchors.verticalCenter: parent.verticalCenter
            width: 7
            height: 7
            radius: width / 2
            color: root.foregroundColor
        }

        MouseArea {
            id: dragArea

            anchors.fill: parent
            acceptedButtons: Qt.LeftButton
            cursorShape: Qt.PointingHandCursor
            enabled: root.available
            preventStealing: true

            function moveTo(pointerX: real): void {
                const travel = Math.max(1, width - handle.width);
                root.moved(Math.max(0, Math.min(1,
                    (pointerX - handle.width / 2) / travel)));
            }

            onPressed: mouse => moveTo(mouse.x)
            onPositionChanged: mouse => moveTo(mouse.x)
        }
    }

    TapHandler {
        acceptedButtons: Qt.RightButton
        enabled: root.available
        onTapped: root.secondaryActivated()
    }
}
