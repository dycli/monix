pragma ComponentBehavior: Bound

import QtQuick

// Sci-fi glyph-scramble reveal for non-text elements (workspace shapes,
// systray icons, media controls, battery icon). Immediately flickers crisp
// geometric glyphs at t=0, then snaps into its real icon/shape once the
// right-to-left wave reaches `startDelay + duration`.
Item {
    id: root

    default property alias content: contentSlot.data

    property bool active: true
    property int trigger: 0
    property int startDelay: 0
    property int duration: 140
    property color glyphColor: Style.foregroundColor
    property int glyphPixelSize: 12
    property string glyphPool: Style.scrambleGlyphs
    property int seed: 0

    property real elapsed: duration
    property int frameTick: 0
    property bool revealing: false

    readonly property bool scrambling: revealing && elapsed < duration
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
            const idx = Math.abs(root.frameTick * 5 + root.seed * 7 + root.startDelay) % root.glyphPool.length;
            return root.glyphPool.charAt(idx);
        }
    }

    Timer {
        id: revealTimer

        interval: 48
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
