pragma ComponentBehavior: Bound

import QtQuick

Item {
    id: root

    implicitWidth: ParasailState.active ? 16 : 0
    implicitHeight: 24
    width: implicitWidth
    height: implicitHeight
    visible: ParasailState.active

    Rectangle {
        id: dot

        anchors.centerIn: parent
        width: 8
        height: 8
        radius: 4
        antialiasing: true
        color: ParasailState.accentColor
        opacity: 1.0

        Behavior on color {
            ColorAnimation { duration: 200 }
        }

        SequentialAnimation on opacity {
            running: ParasailState.active
            loops: Animation.Infinite

            NumberAnimation {
                from: 1.0
                to: 0.55
                duration: 900
                easing.type: Easing.InOutSine
            }

            NumberAnimation {
                from: 0.55
                to: 1.0
                duration: 900
                easing.type: Easing.InOutSine
            }
        }
    }

    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.LeftButton | Qt.RightButton
        cursorShape: Qt.PointingHandCursor
        onClicked: mouse => {
            if (mouse.button === Qt.RightButton)
                ParasailState.stop();
            else
                ParasailState.togglePause();
        }
    }
}
