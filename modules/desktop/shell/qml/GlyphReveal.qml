pragma ComponentBehavior: Bound

import QtQuick

// Sci-fi glyph-scramble reveal for non-text elements (workspace shapes,
// systray icons, media controls, battery icon). Stays hidden until `startDelay`,
// flashes rapidly cycling glyphs for `duration` ms, then reveals its content
// and stops its timer (zero idle CPU).
Item {
    id: root

    default property alias content: contentSlot.data

    property bool active: true
    property int trigger: 0
    property int startDelay: 0
    property int duration: 85
    property color glyphColor: Style.foregroundColor
    property int glyphPixelSize: Style.textFontSize
    property string glyphPool: "·:▫▪◈/\\-"

    property real elapsed: duration
    property int frameTick: 0
    property bool revealing: false

    readonly property bool waiting: revealing && elapsed < 0
    readonly property bool scrambling: revealing && elapsed >= 0 && elapsed < duration
    readonly property bool contentShown: !revealing || elapsed >= duration

    function startReveal(): void {
        elapsed = -startDelay;
        frameTick = 0;
        revealing = true;
        revealTimer.restart();
    }

    onActiveChanged: {
        if (active)
            startReveal();
        else {
            revealing = false;
            revealTimer.stop();
        }
    }

    onTriggerChanged: {
        if (active)
            startReveal();
    }

    Item {
        id: contentSlot

        anchors.fill: parent
        visible: root.contentShown
    }

    Text {
        anchors.centerIn: parent
        visible: root.scrambling
        color: root.glyphColor
        font {
            family: Style.fontFamily
            pixelSize: root.glyphPixelSize
            weight: Style.fontWeight
        }
        renderType: Text.NativeRendering
        text: {
            if (!root.scrambling || root.glyphPool.length === 0)
                return "";
            const idx = Math.abs(root.frameTick * 7 + root.startDelay) % root.glyphPool.length;
            return root.glyphPool.charAt(idx);
        }
    }

    Timer {
        id: revealTimer

        interval: 16
        repeat: true
        running: false
        onTriggered: {
            root.elapsed += interval;
            root.frameTick++;
            if (root.elapsed >= root.duration) {
                root.revealing = false;
                stop();
            }
        }
    }
}
