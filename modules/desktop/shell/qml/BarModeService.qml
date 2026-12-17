pragma Singleton

import QtQuick

QtObject {
    id: root

    // Active top-right surface:
    // "", "hud", "find", "session", "clipboard", "settings".
    property string activeMode: ""
    property string screenName: ""
    property string settingsSection: "network"

    // Transient hardware-key OSD flashed in the same top-right HUD slot:
    // "", "volume", "microphone", "brightness".
    property string transientMode: ""
    property string transientScreenName: ""
    property bool transientVisible: false
    property int transientGeneration: 0

    property bool hudHovered: false
    property bool osdHovered: false

    property Timer hudTimer: Timer {
        interval: 4000
        onTriggered: {
            if (!root.hudHovered && root.activeMode === "hud")
                root.close();
        }
    }

    property Timer transientTimer: Timer {
        interval: 1500
        onTriggered: {
            if (!root.osdHovered)
                root.hideTransient();
        }
    }

    property Timer transientClearTimer: Timer {
        interval: 220
        onTriggered: {
            if (!root.transientVisible) {
                root.transientMode = "";
                root.transientScreenName = "";
            }
        }
    }

    function open(mode: string, targetScreen: string): void {
        if (!targetScreen || targetScreen.length === 0)
            return;
        if (mode !== "hud")
            hudTimer.stop();
        closeTransient();
        activeMode = mode;
        screenName = targetScreen;
        if (mode === "hud") {
            hudTimer.interval = 4000;
            hudTimer.restart();
        }
    }

    function toggle(mode: string, targetScreen: string): void {
        if (activeMode === mode && screenName === targetScreen)
            close();
        else
            open(mode, targetScreen);
    }

    function toggleHud(targetScreen: string): void {
        toggle("hud", targetScreen);
    }

    function showHud(targetScreen: string): void {
        open("hud", targetScreen);
    }

    function close(): void {
        hudTimer.stop();
        activeMode = "";
        screenName = "";
        hudHovered = false;
    }

    function closeIf(mode: string): void {
        if (activeMode === mode)
            close();
    }

    function isOpen(mode: string, targetScreen: string): bool {
        return activeMode === mode && screenName === targetScreen;
    }

    function setHudHovered(hovered: bool): void {
        hudHovered = hovered;
        if (activeMode !== "hud")
            return;
        if (hovered) {
            hudTimer.stop();
        } else {
            hudTimer.interval = 1200;
            hudTimer.restart();
        }
    }

    function setOsdHovered(hovered: bool): void {
        osdHovered = hovered;
        if (!transientVisible)
            return;
        if (hovered) {
            transientTimer.stop();
        } else {
            transientTimer.restart();
        }
    }

    function flash(mode: string, targetScreen: string): void {
        if (!targetScreen || targetScreen.length === 0)
            return;
        if (activeMode === "hud")
            close();
        transientMode = mode;
        transientScreenName = targetScreen;
        transientVisible = true;
        transientGeneration++;
        transientClearTimer.stop();
        if (!osdHovered)
            transientTimer.restart();
    }

    function hideTransient(): void {
        transientTimer.stop();
        transientVisible = false;
        transientClearTimer.restart();
    }

    function closeTransient(): void {
        transientTimer.stop();
        transientClearTimer.stop();
        transientVisible = false;
        transientMode = "";
        transientScreenName = "";
        osdHovered = false;
    }

    function transientFor(targetScreen: string): string {
        return transientScreenName === targetScreen ? transientMode : "";
    }

    function transientVisibleFor(targetScreen: string): bool {
        return transientVisible && transientScreenName === targetScreen;
    }
}
