pragma ComponentBehavior: Bound

import QtQuick

// Fast right-to-left sci-fi glyph-typing decode text.
// Characters materialize from right to left behind a narrow scrambling glyph
// frontier while keeping fixed monospace width (zero horizontal shift).
Text {
    id: root

    property string targetText: ""
    property bool active: true
    property int trigger: 0
    property int duration: 160
    property int startDelay: 0
    property int leadChars: 4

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
        if (elapsed < 0)
            return " ".repeat(len);

        const progress = Math.max(0, Math.min(1, elapsed / Math.max(1, duration)));
        const resolved = Math.floor(progress * len);
        const lockFrom = len - resolved;
        const frontFrom = Math.max(0, lockFrom - leadChars);
        const poolLen = glyphPool.length;
        let out = "";
        for (let i = 0; i < len; i++) {
            const ch = targetText.charAt(i);
            if (ch === " " || i < frontFrom) {
                out += " ";
            } else if (i >= lockFrom) {
                out += ch;
            } else {
                const hash = (i * 31 + frameTick * 19 + ch.charCodeAt(0) * 7) % poolLen;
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
