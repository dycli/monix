pragma ComponentBehavior: Bound

import QtQuick

// Fast sci-fi glyph-scramble decode text.
// When `active` flips true (or `trigger` bumps), characters cycle through
// same-width glyphs and lock left-to-right onto the real string within
// `duration` ms, then stop the timer completely (zero idle CPU).
Text {
    id: root

    property string targetText: ""
    property bool active: true
    property int trigger: 0
    property int duration: 220
    property int startDelay: 0

    readonly property string glyphPool: "0123456789ABCDEF:·▫▪/\\-"

    property real elapsed: duration
    property int frameTick: 0
    property bool decoding: false

    function startDecode(): void {
        if (!targetText || targetText.length === 0) {
            decoding = false;
            elapsed = duration;
            return;
        }
        elapsed = -startDelay;
        frameTick = 0;
        decoding = true;
        decodeTimer.restart();
    }

    onActiveChanged: {
        if (active)
            startDecode();
        else {
            decoding = false;
            decodeTimer.stop();
        }
    }

    onTriggerChanged: {
        if (active)
            startDecode();
    }

    text: {
        if (!decoding || elapsed >= duration)
            return targetText;
        const len = targetText.length;
        if (len === 0)
            return "";
        const progress = Math.max(0, Math.min(1, elapsed / Math.max(1, duration)));
        const locked = Math.floor(progress * len);
        const poolLen = glyphPool.length;
        let out = "";
        for (let i = 0; i < len; i++) {
            const ch = targetText.charAt(i);
            if (ch === " " || i < locked) {
                out += ch;
            } else {
                const hash = (i * 31 + frameTick * 17 + ch.charCodeAt(0) * 7) % poolLen;
                out += glyphPool.charAt(Math.abs(hash));
            }
        }
        return out;
    }

    renderType: Text.NativeRendering

    Timer {
        id: decodeTimer

        interval: 16
        repeat: true
        running: false
        onTriggered: {
            root.elapsed += interval;
            root.frameTick++;
            if (root.elapsed >= root.duration) {
                root.decoding = false;
                stop();
            }
        }
    }
}
