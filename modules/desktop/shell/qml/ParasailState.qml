pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io

QtObject {
    id: root

    readonly property string runtimeDir: Quickshell.env("XDG_RUNTIME_DIR")
    readonly property string socketPath: runtimeDir.length > 0
        ? runtimeDir + "/parasail/hud.sock"
        : ""

    property bool connected: false
    property string mode: "guide"
    property string state: "idle"
    property bool speaking: false
    property bool listening: false
    property string transcript: ""
    property string driver: ""
    property var annotations: []
    property var pendingConfirm: null
    property bool steerPromptOpen: false
    property int reconnectDelayMs: 1500

    readonly property bool active: connected && state !== "idle" && state !== "terminated"
    readonly property bool paused: state === "paused"
    readonly property color accentColor: paused
        ? "#8C857B"
        : (mode === "drive" ? "#E8A44C" : "#5BA4E6")

    property Socket hudSocket: Socket {
        path: root.socketPath
        connected: false

        parser: SplitParser {
            onRead: data => root.handleMessage(data)
        }

        onConnectionStateChanged: {
            root.connected = root.hudSocket.connected;
            if (root.hudSocket.connected) {
                root.reconnectDelayMs = 1500;
            } else {
                root.resetState();
            }
        }

        onError: {
            // Do not set hudSocket.connected = false synchronously here:
            // Quickshell 0.3.2 tears down the underlying QLocalSocket right
            // after emitting error, and re-entrant disconnect causes a SIGSEGV.
            root.reconnectDelayMs = 3000;
            root.resetState();
        }
    }

    // Probe the socket path quietly before connecting so Quickshell does not
    // log repeated QLocalSocket connection errors while Parasail is not running.
    property Process probeProcess: Process {
        command: ["test", "-S", root.socketPath]
        onExited: exitCode => {
            if (exitCode === 0 && !root.hudSocket.connected)
                root.hudSocket.connected = true;
        }
    }

    property Timer reconnectTimer: Timer {
        interval: root.reconnectDelayMs
        repeat: true
        running: !root.hudSocket.connected && root.socketPath.length > 0
        triggeredOnStart: true
        onTriggered: {
            if (!root.probeProcess.running && !root.hudSocket.connected)
                root.probeProcess.running = true;
        }
    }

    function resetState(): void {
        connected = false;
        state = "idle";
        speaking = false;
        listening = false;
        transcript = "";
        annotations = [];
        pendingConfirm = null;
        steerPromptOpen = false;
    }

    function handleMessage(rawLine: string): void {
        const line = rawLine.trim();
        if (line.length === 0)
            return;

        let msg = null;
        try {
            msg = JSON.parse(line);
        } catch (err) {
            return;
        }
        if (!msg || typeof msg.type !== "string")
            return;

        switch (msg.type) {
        case "status":
            if (typeof msg.mode === "string")
                mode = msg.mode;
            if (typeof msg.state === "string")
                state = msg.state;
            if (typeof msg.speaking === "boolean")
                speaking = msg.speaking;
            if (typeof msg.listening === "boolean")
                listening = msg.listening;
            if (typeof msg.transcript === "string")
                transcript = msg.transcript;
            if (typeof msg.driver === "string")
                driver = msg.driver;
            if (state === "idle" || state === "terminated") {
                annotations = [];
                pendingConfirm = null;
                steerPromptOpen = false;
            }
            break;
        case "annotations":
            annotations = Array.isArray(msg.items) ? msg.items : [];
            break;
        case "confirm_request":
            pendingConfirm = {
                "id": String(msg.id || ""),
                "action": String(msg.action || ""),
                "reason": String(msg.reason || "")
            };
            break;
        case "confirm_clear":
            pendingConfirm = null;
            break;
        case "steer_prompt":
            steerPromptOpen = Boolean(msg.open);
            break;
        }
    }

    function sendCommand(payload: var): bool {
        if (!hudSocket.connected)
            return false;
        hudSocket.write(JSON.stringify(payload) + "\n");
        hudSocket.flush();
        return true;
    }

    function connectNow(): void {
        if (!hudSocket.connected && !probeProcess.running && socketPath.length > 0)
            probeProcess.running = true;
    }

    function togglePause(): void {
        if (paused) {
            if (!sendCommand({ "cmd": "resume" }))
                Quickshell.execDetached(["parasail", "ctl", "resume"]);
        } else {
            if (!sendCommand({ "cmd": "pause" }))
                Quickshell.execDetached(["parasail", "ctl", "pause"]);
        }
    }

    function stop(): void {
        if (!sendCommand({ "cmd": "stop" }))
            Quickshell.execDetached(["parasail", "ctl", "stop"]);
    }

    function toggleMode(): void {
        if (!sendCommand({ "cmd": "toggle_mode" }))
            Quickshell.execDetached(["parasail", "ctl", "toggle-mode"]);
    }

    function openSteerPrompt(): void {
        if (active)
            steerPromptOpen = true;
    }

    function closeSteerPrompt(): void {
        steerPromptOpen = false;
    }

    function sendTextSteer(text: string): void {
        const trimmed = text.trim();
        steerPromptOpen = false;
        if (trimmed.length > 0)
            sendCommand({ "cmd": "text_steer", "text": trimmed });
    }

    function confirmAction(): void {
        if (!pendingConfirm)
            return;
        const id = pendingConfirm.id;
        pendingConfirm = null;
        sendCommand({ "cmd": "confirm", "id": id });
    }

    function cancelAction(): void {
        if (!pendingConfirm)
            return;
        const id = pendingConfirm.id;
        pendingConfirm = null;
        sendCommand({ "cmd": "cancel", "id": id });
    }

    function clearAnnotations(): void {
        annotations = [];
        sendCommand({ "cmd": "clear_annotations" });
    }
}
