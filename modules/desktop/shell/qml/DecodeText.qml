pragma ComponentBehavior: Bound

import QtQuick

// Sci-fi terminal glyph-scramble decode text.
// At t=0 every non-space character is immediately visible cycling through
// crisp monospace glyphs (~36ms step so each glyph reads clearly), then locks
// right-to-left onto the real characters one at a time.
Text {
    id: root

    property string targetText: ""
    property bool active: true
    property int trigger: 0
    property int duration: 240
    property int startDelay: 0

    readonly property string glyphPool: "0123456789ABCDEFGHKMNPRSTVWXYZ#$%&@+=?"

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

        // Before startDelay elapses, all characters still scramble in place
        // so the full label is alive immediately with zero slide or wipe.
        const progress = elapsed <= 0 ? 0 : Math.min(1, elapsed / Math.max(1, duration));
        const resolved = Math.floor(progress * len);
        const lockFrom = len - resolved;
        const poolLen = glyphPool.length;
        let out = "";
        for (let i = 0; i < len; i++) {
            const ch = targetText.charAt(i);
            if (ch === " " || i >= lockFrom) {
                out += ch;
            } else {
                const hash = (i * 37 + frameTick * 13 + ch.charCodeAt(0) * 7) % poolLen;
                out += glyphPool.charAt(Math.abs(hash));
            }
        }
        return out;
    }

    renderType: Text.NativeRendering

    Timer {
        id: decodeTimer

        interval: 36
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
