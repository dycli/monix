import QtQuick
import Quickshell

DecodeText {
    id: root

    signal clicked

    property string format: "HH:mm"
    property int fontPixelSize: Style.textFontSize
    property color foregroundColor: Style.foregroundColor

    targetText: Qt.formatDateTime(clock.date, format)
    duration: 210
    color: root.foregroundColor
    font {
        family: Style.fontFamily
        pixelSize: root.fontPixelSize
        weight: Style.fontWeight
    }

    SystemClock {
        id: clock
        precision: SystemClock.Minutes
    }

    MouseArea {
        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        onClicked: root.clicked()
    }
}
