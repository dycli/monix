pragma Singleton

import QtQuick

QtObject {
    readonly property string fontFamily: "ComicCodeLigatures Nerd Font"
    readonly property int fontWeight: 500
    // Unified sci-fi glyph pool verified 100% native monospace in ComicCodeLigatures Nerd Font.
    readonly property string scrambleGlyphs: "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ#$%&@+=?!*/\\<>[]{}~^|§¤¥£¢µ±×÷≠≈∞∑∏√∂∆ΩΣΨΛΦΞΠЖЙФЯБГДЗЛЦШЩЮ░▒▓■▲▼○●"

    // Light ink (on dark popout glass, fullscreen windows, or dark desktop sky).
    readonly property color foregroundColor: "#ffffff"
    readonly property color inactiveWorkspaceColor: "#c5c9d0"
    readonly property color lowBatteryColor: "#ff453a"

    // Dark ink (directly on the 25px Mac OS 9 Platinum hyprbars titlebar).
    readonly property color titlebarForegroundColor: "#222222"
    readonly property color titlebarMutedColor: "#6e6e6e"
    readonly property color titlebarLowBatteryColor: "#c92a2a"
    readonly property color titlebarContrastColor: "#e5e5e5"

    readonly property color panelColor: "#151515"
    readonly property color panelBorderColor: "#343434"
    readonly property color panelMutedColor: "#a9adb4"
    readonly property color popupSurfaceColor: "#b8151515"
    readonly property color popupBorderColor: "#26ffffff"

    readonly property int popupRadius: 10
    readonly property int popupGap: 6
    // Visual grey titlebar spans y = 0..27 (border_size = 2 + bar_height = 25),
    // whose exact vertical centerline is 13.5px; placing the 25px HUD at y = 1..26
    // matches that 13.5px centerline exactly.
    readonly property int hudTopMargin: 1
    readonly property int hudHeight: 25
    readonly property int barHeight: 27
    readonly property int hudRightMargin: 10
    readonly property int popoutTopMargin: barHeight + popupGap
    readonly property int popoutRightMargin: 10

    readonly property int iconFontSize: 14
    readonly property int smallFontSize: 10
    readonly property int textFontSize: 10
    readonly property int panelFontSize: 12
    readonly property int panelTitleFontSize: 15
    readonly property int barItemGap: 14
}
