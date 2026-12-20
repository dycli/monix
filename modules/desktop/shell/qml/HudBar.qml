pragma ComponentBehavior: Bound

import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland
import QtQuick

// Barless top-right status & hardware-OSD overlay.
// Reserves zero screen height (exclusiveZone: 0) and draws no background box,
// nesting cleanly inside the 25px Platinum hyprbars titlebar when popped out.
Variants {
    model: Quickshell.screens

    delegate: PanelWindow {
        id: window

        required property var modelData

        readonly property string screenName: modelData.name
        readonly property bool hudOpen: BarModeService.isOpen("hud", screenName)
        readonly property bool sessionOpen: BarModeService.isOpen("session", screenName)
        readonly property string transientMode: BarModeService.transientFor(screenName)
        readonly property bool transientVisible: BarModeService.transientVisibleFor(screenName)
        readonly property bool osdOpen: !hudOpen && transientVisible && transientMode !== ""
        readonly property bool shown: hudOpen || osdOpen
        readonly property bool pinnedIdle: PowerService.idleInhibited
        readonly property bool pinnedWorkspacesVisible: !sessionOpen

        // Remember which content was last active so the close animation keeps
        // the right items visible while gliding out.
        property string visualKind: ""
        property real anim: shown ? 1 : 0

        readonly property var activeMonitor: {
            const monitors = Hyprland.monitors?.values || [];
            return monitors.find(candidate => candidate.name === screenName) || null;
        }
        readonly property var activeWorkspace: activeMonitor?.activeWorkspace || null
        readonly property int activeWorkspaceId: activeWorkspace ? activeWorkspace.id : 0
        property int lastWorkspaceId: -1
        property int geometryTick: 0

        Component.onCompleted: {
            lastWorkspaceId = activeWorkspaceId;
            Hyprland.refreshToplevels();
        }

        onShownChanged: {
            if (shown) {
                Hyprland.refreshToplevels();
                PowerService.refreshIdle();
            }
        }

        onActiveWorkspaceIdChanged: {
            if (activeWorkspaceId <= 0)
                return;
            lastWorkspaceId = activeWorkspaceId;
            Hyprland.refreshToplevels();
        }

        Connections {
            target: Hyprland

            function onRawEvent(event) {
                const name = event.name;
                if (name === "movewindow" || name === "movewindowv2"
                    || name === "changefloatingmode" || name === "fullscreen"
                    || name === "openwindow" || name === "closewindow"
                    || name === "workspace" || name === "workspacev2"
                    || name === "activewindow" || name === "activewindowv2") {
                    Hyprland.refreshToplevels();
                    window.geometryTick++;
                }
            }
        }

        readonly property bool hasWorkspaceWindows: (activeWorkspace?.toplevels?.values?.length || 0) > 0

        // Track live window geometry (e.g. while dragging a window by its titlebar)
        // only while the HUD/OSD is shown; Hyprland.onRawEvent covers idle window changes.
        Timer {
            interval: 140
            repeat: true
            running: window.visible && window.shown
            onTriggered: {
                Hyprland.refreshToplevels();
                window.geometryTick++;
            }
        }

        readonly property bool onTitlebar: {
            void geometryTick;
            if (!activeWorkspace || !activeMonitor)
                return false;
            const wins = activeWorkspace.toplevels?.values || [];
            if (wins.length === 0)
                return false;

            const monX = activeMonitor.x;
            const monY = activeMonitor.y;
            const scale = (activeMonitor.scale && activeMonitor.scale > 0) ? activeMonitor.scale : 1;
            const transform = activeMonitor.lastIpcObject?.transform || 0;
            const rotated = transform === 1 || transform === 3 || transform === 5 || transform === 7;
            const monW = Math.round((rotated ? activeMonitor.height : activeMonitor.width) / scale);
            const sampleX = monX + monW - Style.hudRightMargin - 10;
            const sampleY = monY + Style.hudTopMargin + Math.floor(Style.hudHeight / 2);

            let hasHit = false;
            for (let i = 0; i < wins.length; i++) {
                const obj = wins[i].lastIpcObject;
                if (!obj || !obj.at || !obj.size) {
                    if (!activeWorkspace.hasFullscreen)
                        hasHit = true;
                    continue;
                }
                if (obj.hidden === true || obj.mapped === false || (obj.class || "") === "")
                    continue;
                // True fullscreen (mode 2) hides hyprbars; maximized (mode 1) keeps it.
                if (obj.fullscreen === 2 || obj.fullscreenClient === 2)
                    return false;
                const barLeft = obj.at[0] - 2;
                const barRight = obj.at[0] + obj.size[0] + 2;
                const barTop = obj.at[1] - Style.hudHeight - 2;
                const barBottom = obj.at[1];
                if (barLeft <= sampleX && barRight >= sampleX
                    && barTop <= sampleY && barBottom >= sampleY) {
                    hasHit = true;
                }
            }
            return hasHit;
        }

        property color fgColor: onTitlebar
            ? Style.titlebarForegroundColor : Style.foregroundColor
        property color mutedColor: onTitlebar
            ? Style.titlebarMutedColor : Style.inactiveWorkspaceColor
        readonly property color dangerColor: onTitlebar
            ? Style.titlebarLowBatteryColor : Style.lowBatteryColor
        readonly property color contrastColor: onTitlebar
            ? Style.titlebarContrastColor : Style.panelColor
        readonly property bool lowBattery: PowerService.hasBattery
            && PowerService.percentage <= 15 && !PowerService.charging

        readonly property bool wifiConnected: NetworkState.available
            && NetworkState.wifiDevice !== null
            && (NetworkState.wifiDevice.connected || NetworkState.connectedWifiNetwork !== null)
        readonly property bool networkOffline: NetworkState.available
            && !wifiConnected && !NetworkState.wiredConnected
        readonly property bool hasNetwork: wifiConnected || networkOffline
        readonly property string networkIcon: wifiConnected ? "󰖩" : "󰖪"
        readonly property bool hasBtConnected: BluetoothState.connected
        readonly property string btBatteryText: {
            const dev = BluetoothState.connectedDevice;
            if (!dev || !dev.batteryAvailable)
                return "";
            return Math.round(dev.battery * 100) + "%";
        }
        readonly property int rightStatusExtraDelay: (PowerService.hasBattery ? 70 : 0)
            + (hasNetwork ? 40 : 0) + (hasBtConnected ? 55 : 0)
        readonly property int pinnedWaveDelay: pinnedWorkspacesVisible
            ? Math.max(1, pinnedWorkspaces.workspaceIds.length) * 45 : 0

        readonly property real mainContentWidth: visualKind === "osd"
            ? osdRow.implicitWidth : (visualKind === "hud" ? hudRow.implicitWidth : 0)
        readonly property real pinnedWidth: pinnedRow.visible ? pinnedRow.implicitWidth : 0
        readonly property real pinnedLead: pinnedWidth > 0
            ? (pinnedWidth + (mainContentWidth > 0 ? 22 : 0)) : 0

        screen: modelData
        color: "transparent"
        implicitHeight: Style.hudHeight
        implicitWidth: Math.max(1, Math.ceil(mainContentWidth + pinnedLead) + 12)
        exclusiveZone: 0
        visible: pinnedWorkspacesVisible || pinnedIdle || shown || anim > 0.001

        anchors {
            top: true
            right: true
        }
        margins {
            top: Style.hudTopMargin
            right: 4
        }

        WlrLayershell.layer: WlrLayer.Top
        WlrLayershell.namespace: "kestrel:hud"
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

        onHudOpenChanged: {
            if (hudOpen)
                visualKind = "hud";
        }
        onOsdOpenChanged: {
            if (osdOpen)
                visualKind = "osd";
        }
        onVisibleChanged: {
            if (!visible && !shown)
                visualKind = "";
        }
        onAnimChanged: {
            if (!shown && anim <= 0.001)
                visualKind = "";
        }

        Behavior on anim {
            NumberAnimation {
                duration: window.shown ? 0 : 110
                easing.type: Easing.InCubic
            }
        }

        Behavior on fgColor {
            ColorAnimation { duration: 140 }
        }
        Behavior on mutedColor {
            ColorAnimation { duration: 140 }
        }

        HoverHandler {
            id: hudHover

            onHoveredChanged: {
                if (window.hudOpen)
                    BarModeService.setHudHovered(hovered);
                else if (window.osdOpen)
                    BarModeService.setOsdHovered(hovered);
            }
        }

        // Always-visible pinned top-right strip: fixed workspace switcher with a
        // permanently reserved right-hand slot for the small idle-inhibit dot so
        // toggling idle inhibit never shifts the workspace switcher.
        Row {
            id: pinnedRow

            anchors {
                right: parent.right
                verticalCenter: parent.verticalCenter
            }
            height: Style.hudHeight
            spacing: 0
            visible: window.pinnedWorkspacesVisible || window.pinnedIdle

            Workspaces {
                id: pinnedWorkspaces

                anchors.verticalCenter: parent.verticalCenter
                visible: window.pinnedWorkspacesVisible
                screenName: window.screenName
                foregroundColor: window.fgColor
                inactiveColor: window.mutedColor
                revealActive: window.hudOpen
                revealBaseDelay: 0
                revealStepDelay: 45
            }

            Item {
                id: pinnedIdleSlot

                anchors.verticalCenter: parent.verticalCenter
                width: 10
                height: Style.hudHeight
                visible: window.pinnedWorkspacesVisible || window.pinnedIdle

                Rectangle {
                    anchors.centerIn: parent
                    width: 5
                    height: 5
                    radius: 2.5
                    antialiasing: true
                    color: window.fgColor
                    opacity: window.pinnedIdle ? 1 : 0

                    Behavior on opacity {
                        NumberAnimation { duration: 140 }
                    }
                }

                MouseArea {
                    anchors.fill: parent
                    enabled: window.pinnedIdle
                    cursorShape: Qt.PointingHandCursor
                    onClicked: PowerService.toggleIdleInhibit()
                }
            }
        }

        Item {
            id: container

            anchors {
                top: parent.top
                bottom: parent.bottom
                left: parent.left
                right: pinnedRow.visible && pinnedRow.implicitWidth > 0 ? pinnedRow.left : parent.right
                rightMargin: pinnedRow.visible && pinnedRow.implicitWidth > 0 ? 22 : 0
            }
            opacity: window.anim

            // Full Super-tap HUD: right-to-left glyph wave to the left of pinned [Workspaces] [·]:
            // [Media + Systray]  [Bluetooth + Battery + Network]  [Clock]
            Row {
                id: hudRow

                anchors {
                    right: parent.right
                    verticalCenter: parent.verticalCenter
                }
                height: Style.hudHeight
                spacing: 22
                visible: window.visualKind === "hud"

                Row {
                    id: mediaTrayGroup

                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 10
                    visible: (MediaState.available && media.implicitWidth > 0) || tray.hasItems

                    MediaBar {
                        id: media

                        anchors.verticalCenter: parent.verticalCenter
                        foregroundColor: window.fgColor
                        revealActive: window.hudOpen
                        revealBaseDelay: window.pinnedWaveDelay + 290 + window.rightStatusExtraDelay
                        visible: MediaState.available && implicitWidth > 0
                    }

                    SystemTrayView {
                        id: tray

                        anchors.verticalCenter: parent.verticalCenter
                        foregroundColor: window.fgColor
                        darkInk: window.onTitlebar
                        revealActive: window.hudOpen
                        revealBaseDelay: window.pinnedWaveDelay + 200 + window.rightStatusExtraDelay
                    }
                }

                // Connectivity + power group: Bluetooth (if connected), Battery (if present), Wi-Fi/Ethernet
                Row {
                    id: statusGroup

                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 10
                    visible: window.hasBtConnected || PowerService.hasBattery || window.hasNetwork

                    Item {
                        id: bluetoothGroup

                        anchors.verticalCenter: parent.verticalCenter
                        visible: window.hasBtConnected
                        implicitWidth: bluetoothRow.implicitWidth
                        implicitHeight: Style.hudHeight

                        Row {
                            id: bluetoothRow

                            anchors.verticalCenter: parent.verticalCenter
                            spacing: 4

                            GlyphReveal {
                                anchors.verticalCenter: parent.verticalCenter
                                width: 16
                                height: Style.hudHeight
                                active: window.hudOpen
                                startDelay: window.pinnedWaveDelay + 145 + (PowerService.hasBattery ? 60 : 0) + (window.hasNetwork ? 35 : 0)
                                duration: 140
                                seed: 41
                                glyphColor: window.fgColor

                                Text {
                                    anchors.centerIn: parent
                                    color: window.fgColor
                                    font {
                                        family: Style.fontFamily
                                        pixelSize: Style.iconFontSize
                                        weight: Style.fontWeight
                                    }
                                    renderType: Text.NativeRendering
                                    text: BluetoothState.icon
                                }
                            }

                            DecodeText {
                                anchors.verticalCenter: parent.verticalCenter
                                height: Style.hudHeight
                                verticalAlignment: Text.AlignVCenter
                                visible: window.btBatteryText.length > 0
                                active: window.hudOpen && window.hasBtConnected
                                startDelay: window.pinnedWaveDelay + 120 + (PowerService.hasBattery ? 60 : 0) + (window.hasNetwork ? 35 : 0)
                                duration: 140
                                color: window.fgColor
                                font {
                                    family: Style.fontFamily
                                    pixelSize: Style.textFontSize
                                    weight: Style.fontWeight
                                }
                                targetText: window.btBatteryText
                            }
                        }

                        MouseArea {
                            anchors.fill: parent
                            cursorShape: Qt.PointingHandCursor
                            onClicked: BarModeService.openSettings("bluetooth", window.screenName)
                        }
                    }

                    Row {
                        id: batteryGroup

                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 6
                        visible: PowerService.hasBattery

                        GlyphReveal {
                            anchors.verticalCenter: parent.verticalCenter
                            width: 21
                            height: Style.hudHeight
                            active: window.hudOpen
                            startDelay: window.pinnedWaveDelay + 190 + (window.hasNetwork ? 35 : 0)
                            duration: 140
                            seed: 31
                            glyphColor: window.lowBattery ? window.dangerColor : window.fgColor

                            BatteryIcon {
                                anchors.centerIn: parent
                                percentage: PowerService.percentage
                                charging: PowerService.charging
                                full: PowerService.full
                                color: window.lowBattery ? window.dangerColor : window.fgColor
                                contrastColor: window.contrastColor
                            }
                        }

                        DecodeText {
                            anchors.verticalCenter: parent.verticalCenter
                            height: Style.hudHeight
                            verticalAlignment: Text.AlignVCenter
                            active: window.hudOpen
                            duration: 150
                            startDelay: window.pinnedWaveDelay + 130 + (window.hasNetwork ? 35 : 0)
                            color: window.lowBattery ? window.dangerColor : window.fgColor
                            font {
                                family: Style.fontFamily
                                pixelSize: Style.textFontSize
                                weight: Style.fontWeight
                            }
                            targetText: PowerService.percentage + "%"
                        }
                    }

                    GlyphReveal {
                        id: networkIndicator

                        anchors.verticalCenter: parent.verticalCenter
                        width: 18
                        height: Style.hudHeight
                        visible: window.hasNetwork
                        active: window.hudOpen
                        startDelay: window.pinnedWaveDelay + 125
                        duration: 140
                        seed: 47
                        glyphColor: window.fgColor

                        Text {
                            anchors.centerIn: parent
                            color: window.fgColor
                            font {
                                family: Style.fontFamily
                                pixelSize: Style.iconFontSize
                                weight: Style.fontWeight
                            }
                            renderType: Text.NativeRendering
                            text: window.networkIcon
                        }

                        MouseArea {
                            anchors.fill: parent
                            cursorShape: Qt.PointingHandCursor
                            onClicked: BarModeService.openSettings("network", window.screenName)
                        }
                    }
                }

                Clock {
                    anchors.verticalCenter: parent.verticalCenter
                    height: Style.hudHeight
                    verticalAlignment: Text.AlignVCenter
                    active: window.hudOpen
                    startDelay: window.pinnedWaveDelay
                    foregroundColor: window.fgColor
                    fontPixelSize: Style.textFontSize
                    format: "ddd MMM d  h:mm AP"
                    onClicked: BarModeService.closeIf("hud")
                }
            }

            // Hardware key OSD in the exact same top-right titlebar spot
            Row {
                id: osdRow

                anchors {
                    right: parent.right
                    verticalCenter: parent.verticalCenter
                }
                height: Style.hudHeight
                spacing: 8
                visible: window.visualKind === "osd"

                BarSlider {
                    anchors.verticalCenter: parent.verticalCenter
                    visible: window.transientMode === "volume"
                    available: AudioState.available
                    icon: AudioState.icon
                    iconLeftAligned: true
                    value: AudioState.volume / 100
                    foregroundColor: window.fgColor
                    trackColor: window.mutedColor
                    onIconActivated: AudioState.toggleMute()
                    onMoved: value => AudioState.setVolume(value)
                    onSecondaryActivated: AudioState.toggleMute()
                }

                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    height: Style.hudHeight
                    verticalAlignment: Text.AlignVCenter
                    visible: window.transientMode === "volume"
                    color: window.fgColor
                    font {
                        family: Style.fontFamily
                        pixelSize: Style.textFontSize
                        weight: Style.fontWeight
                    }
                    renderType: Text.NativeRendering
                    text: AudioState.muted ? "Muted" : AudioState.volume + "%"
                }

                Row {
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 6
                    visible: window.transientMode === "microphone"

                    Text {
                        anchors.verticalCenter: parent.verticalCenter
                        height: Style.hudHeight
                        verticalAlignment: Text.AlignVCenter
                        color: window.fgColor
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.iconFontSize
                            weight: Style.fontWeight
                        }
                        renderType: Text.NativeRendering
                        text: AudioState.sourceIcon
                    }

                    DecodeText {
                        anchors.verticalCenter: parent.verticalCenter
                        height: Style.hudHeight
                        verticalAlignment: Text.AlignVCenter
                        active: window.osdOpen && window.transientMode === "microphone"
                        duration: 160
                        color: window.fgColor
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.textFontSize
                            weight: Style.fontWeight
                        }
                        targetText: AudioState.sourceMuted ? "Mic muted" : "Mic live"
                    }
                }

                BarSlider {
                    anchors.verticalCenter: parent.verticalCenter
                    visible: window.transientMode === "brightness"
                    available: BrightnessState.available
                    icon: BrightnessState.internalAvailable ? "󰌢" : "󰍹"
                    iconAvailable: true
                    iconLeftAligned: true
                    value: BrightnessState.level
                    foregroundColor: window.fgColor
                    trackColor: window.mutedColor
                    onMoved: value => BrightnessState.setLevel(value)
                }

                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    height: Style.hudHeight
                    verticalAlignment: Text.AlignVCenter
                    visible: window.transientMode === "brightness"
                    color: window.fgColor
                    font {
                        family: Style.fontFamily
                        pixelSize: Style.textFontSize
                        weight: Style.fontWeight
                    }
                    renderType: Text.NativeRendering
                    text: Math.round(BrightnessState.level * 100) + "%"
                }

                Row {
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 6
                    visible: window.transientMode === "idle"

                    Text {
                        anchors.verticalCenter: parent.verticalCenter
                        height: Style.hudHeight
                        verticalAlignment: Text.AlignVCenter
                        color: window.fgColor
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.textFontSize
                            weight: Style.fontWeight
                        }
                        renderType: Text.NativeRendering
                        text: ""
                    }

                    DecodeText {
                        anchors.verticalCenter: parent.verticalCenter
                        height: Style.hudHeight
                        verticalAlignment: Text.AlignVCenter
                        active: window.osdOpen && window.transientMode === "idle"
                        trigger: BarModeService.transientGeneration
                        duration: 160
                        color: window.fgColor
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.textFontSize
                            weight: Style.fontWeight
                        }
                        targetText: PowerService.idleInhibited ? "Awake on" : "Awake off"
                    }
                }
            }
        }
    }
}
