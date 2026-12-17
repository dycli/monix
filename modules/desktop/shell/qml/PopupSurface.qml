import QtQuick

Rectangle {
    anchors.fill: parent
    antialiasing: true
    color: Style.popupSurfaceColor
    radius: Style.popupRadius
    border {
        color: Style.popupBorderColor
        width: 1
    }
}
