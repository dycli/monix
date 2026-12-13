pragma Singleton

import QtQuick

QtObject {
    id: root

    // Active panel or inline bar mode:
    // "", "session", "system", "find", "edit", "view", "tools", "settings", "clock".
    property string activeMode: ""
    property string screenName: ""
    property bool wantsKeyboard: false
    // Active secondary flyout for panels that host submenus:
    // "edit": "clipboard" | "emoji" | ""; "view": "layout" | "".
    property string subMode: ""
    property string settingsSection: "network"

    property string transientMode: ""
    property string transientScreenName: ""
    property bool transientVisible: false
    property int transientGeneration: 0

    readonly property var menuBarModes: ["system", "find", "edit", "view", "tools"]
    readonly property bool barModeActive: activeMode === "session"

    property Timer transientTimer: Timer {
        interval: 1300
        onTriggered: root.hideTransient()
    }

    property Timer transientClearTimer: Timer {
        interval: 190
        onTriggered: {
            root.transientMode = "";
            root.transientScreenName = "";
        }
    }

    function open(mode: string, targetScreen: string, keyboard: bool): void {
        if (mode === "session")
            closeTransient();
        activeMode = mode;
        screenName = targetScreen;
        wantsKeyboard = keyboard || false;
        subMode = "";
    }

    function toggle(mode: string, targetScreen: string, keyboard: bool): void {
        if (activeMode === mode && screenName === targetScreen)
            close();
        else
            open(mode, targetScreen, keyboard);
    }

    function close(): void {
        if (barModeActive)
            closeTransient();
        activeMode = "";
        screenName = "";
        wantsKeyboard = false;
        subMode = "";
    }

    function closeIf(mode: string): void {
        if (activeMode === mode)
            close();
    }

    function isOpen(mode: string, targetScreen: string): bool {
        return activeMode === mode && screenName === targetScreen;
    }

    function isMenuBarOpen(targetScreen: string): bool {
        return screenName === targetScreen && menuBarModes.indexOf(activeMode) >= 0;
    }

    // True when an inline bar mode (currently "session") owns the right rail.
    function isActive(targetScreen: string): bool {
        return barModeActive && screenName === targetScreen;
    }

    function openSettingsSection(targetScreen: string, targetSection: string): void {
        settingsSection = targetSection;
        open("settings", targetScreen, false);
    }

    function toggleSubMode(mode: string, sub: string, targetScreen: string): void {
        if (activeMode === mode && screenName === targetScreen && subMode === sub) {
            close();
            return;
        }
        open(mode, targetScreen, false);
        subMode = sub;
    }

    function showSubMode(mode: string, sub: string, targetScreen: string): void {
        if (activeMode === mode && screenName === targetScreen)
            subMode = sub;
    }

    function hideSubMode(mode: string): void {
        if (activeMode === mode)
            subMode = "";
    }

    function isSubModeOpen(mode: string, sub: string, targetScreen: string): bool {
        return activeMode === mode && screenName === targetScreen && subMode === sub;
    }

    function flash(mode: string, targetScreen: string): void {
        if (barModeActive)
            return;
        transientMode = mode;
        transientScreenName = targetScreen;
        transientVisible = true;
        transientGeneration++;
        transientClearTimer.stop();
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
    }

    function transientFor(targetScreen: string): string {
        return transientScreenName === targetScreen ? transientMode : "";
    }

    function transientVisibleFor(targetScreen: string): bool {
        return transientVisible && transientScreenName === targetScreen;
    }
}
