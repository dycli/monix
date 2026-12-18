pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland

// Centered Spotlight/Raycast-style command box: searches apps, settings, and
// files in one place, and opens Settings sections inline inside the same box.
PanelWindow {
    id: root

    required property string screenName
    required property var targetScreen

    property int selectedIndex: 0
    readonly property bool shown: BarModeService.isOpen("find", screenName)
    readonly property bool inSettings: BarModeService.settingsSection.length > 0
    property real anim: shown ? 1 : 0

    readonly property real screenHeight: targetScreen ? targetScreen.height : 900
    readonly property int topOffset: Math.max(48, Math.round(screenHeight * 0.14))
    readonly property int maxPanelHeight: Math.max(380, Math.round(screenHeight - topOffset - 72))
    readonly property int cardWidth: 580
    readonly property int cardHeight: inSettings
        ? Math.min(620, maxPanelHeight) : Math.min(460, maxPanelHeight)
    property real dragOffsetX: 0
    property real dragOffsetY: 0
    property bool dragging: false
    property real dragStartMouseX: 0
    property real dragStartMouseY: 0
    property real dragStartOffsetX: 0
    property real dragStartOffsetY: 0

    readonly property string queryText: search.text.trim()
    readonly property bool searching: queryText.length > 0

    readonly property var settingCatalog: {
        const list = [];
        if (NetworkState.available
                && (NetworkState.wiredDevice !== null || NetworkState.wifiDevice !== null)) {
            list.push({
                "kind": "setting",
                "key": "network",
                "icon": "󰖩",
                "name": "Wi-Fi & Network",
                "shortLabel": "Network",
                "subtitle": "Wi-Fi, Ethernet, connections",
                "keywords": "wifi wi-fi internet ethernet network ssid vpn connection"
            });
        }
        if (BluetoothState.available) {
            list.push({
                "kind": "setting",
                "key": "bluetooth",
                "icon": "󰂯",
                "name": "Bluetooth",
                "shortLabel": "Bluetooth",
                "subtitle": "Devices, headphones, pairing",
                "keywords": "bluetooth bt headphones speaker audio pair devices"
            });
        }
        list.push(
            {
                "kind": "setting",
                "key": "sound",
                "icon": "",
                "name": "Sound & Audio",
                "shortLabel": "Sound",
                "subtitle": "Output, microphone, volume",
                "keywords": "sound audio volume speaker mic microphone input output mute pipewire"
            },
            {
                "kind": "setting",
                "key": "display",
                "icon": "󰍹",
                "name": "Display & Brightness",
                "shortLabel": "Display",
                "subtitle": "Monitors, scale, brightness, night light",
                "keywords": "display monitor screen resolution refresh brightness night light sunset color"
            },
            {
                "kind": "setting",
                "key": "input",
                "icon": "󰌌",
                "name": "Keyboard & Touchpad",
                "shortLabel": "Input",
                "subtitle": "Pointer speed, scroll, typing",
                "keywords": "input keyboard mouse touchpad scroll sensitivity tap repeat layout"
            },
            {
                "kind": "setting",
                "key": "power",
                "icon": "󰐥",
                "name": "Power & Battery",
                "shortLabel": "Power",
                "subtitle": "Power profile, idle lock, sleep",
                "keywords": "power battery profile sleep lock idle suspend performance balanced saver"
            }
        );
        return list;
    }

    readonly property var matchedSettings: {
        if (!searching)
            return [];
        const needle = queryText.toLowerCase();
        const terms = needle.split(/\s+/).filter(t => t.length > 0);
        const matches = [];
        for (const s of settingCatalog) {
            const hay = (s.name + " " + s.subtitle + " " + s.keywords + " settings").toLowerCase();
            if (terms.every(t => hay.indexOf(t) >= 0))
                matches.push(s);
        }
        return matches;
    }

    readonly property var results: {
        const items = [];
        if (!searching) {
            for (const app of LauncherService.recent(8)) {
                items.push({
                    "kind": "app",
                    "icon": "󰀻",
                    "name": app.name,
                    "subtitle": app.comment || "",
                    "tag": "App",
                    "app": app
                });
            }
            return items;
        }

        // Settings matches
        for (const s of matchedSettings) {
            items.push({
                "kind": "setting",
                "icon": s.icon,
                "name": s.name,
                "subtitle": s.subtitle,
                "tag": "Setting",
                "key": s.key
            });
        }

        // Application matches
        for (const app of LauncherService.results(queryText, 14)) {
            items.push({
                "kind": "app",
                "icon": "󰀻",
                "name": app.name,
                "subtitle": app.comment || "",
                "tag": "App",
                "app": app
            });
        }

        // File & folder matches
        for (const f of FileSearchService.results) {
            items.push({
                "kind": f.kind,
                "icon": f.isDir ? "󰉋" : "󰈙",
                "name": f.name,
                "subtitle": f.subtitle,
                "tag": f.isDir ? "Folder" : "File",
                "file": f
            });
        }
        return items;
    }

    function ensureValidSettingsSection(): void {
        if (!inSettings)
            return;
        if (!settingCatalog.some(s => s.key === BarModeService.settingsSection)) {
            BarModeService.settingsSection = settingCatalog.length > 0 ? settingCatalog[0].key : "sound";
        }
    }

    function moveSelection(offset: int): void {
        if (results.length === 0)
            return;
        selectedIndex = (selectedIndex + offset + results.length) % results.length;
        entries.positionViewAtIndex(selectedIndex, ListView.Contain);
    }

    function activateItem(item, mode: string): void {
        if (!item)
            return;
        if (item.kind === "setting") {
            BarModeService.settingsSection = item.key;
        } else if (item.kind === "app") {
            LauncherService.launch(item.app, mode || "normal");
        } else if (item.kind === "file" || item.kind === "folder") {
            FileSearchService.openItem(item.file, mode === "floating");
        }
    }

    function activateSelected(): void {
        if (results.length > 0 && selectedIndex >= 0 && selectedIndex < results.length)
            activateItem(results[selectedIndex], "normal");
    }

    function handleEscape(): void {
        if (inSettings) {
            BarModeService.backToSearch();
            focusTimer.start();
        } else {
            BarModeService.closeIf("find");
        }
    }

    color: "transparent"
    screen: targetScreen
    visible: shown || anim > 0.001

    anchors {
        top: true
        bottom: true
        left: true
        right: true
    }
    exclusiveZone: 0

    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "kestrel:popout"
    WlrLayershell.keyboardFocus: root.shown
        ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

    Behavior on anim {
        NumberAnimation {
            duration: root.shown ? 45 : 70
            easing.type: root.shown ? Easing.OutCubic : Easing.InCubic
        }
    }

    onResultsChanged: selectedIndex = Math.min(selectedIndex, Math.max(0, results.length - 1))
    onSettingCatalogChanged: ensureValidSettingsSection()
    onInSettingsChanged: {
        if (inSettings) {
            ensureValidSettingsSection();
        } else if (shown) {
            focusTimer.start();
        }
    }
    onShownChanged: {
        if (shown) {
            search.text = "";
            FileSearchService.clear();
            selectedIndex = 0;
            ensureValidSettingsSection();
            if (!inSettings)
                focusTimer.start();
        } else {
            root.dragging = false;
            FileSearchService.clear();
        }
    }

    HyprlandFocusGrab {
        active: root.shown
        windows: [root]
        onCleared: BarModeService.closeIf("find")
    }

    Timer {
        id: focusTimer

        interval: 0
        onTriggered: search.forceActiveFocus()
    }

    Shortcut {
        enabled: root.shown
        context: Qt.ApplicationShortcut
        sequence: "Escape"
        onActivated: root.handleEscape()
    }

    // Clicking the transparent backdrop outside the card closes the launcher.
    MouseArea {
        anchors.fill: parent
        onPressed: BarModeService.closeIf("find")
    }

    Item {
        id: card

        readonly property real defaultX: Math.round((root.width - width) / 2)
        readonly property real defaultY: root.topOffset

        width: root.cardWidth
        height: root.cardHeight
        x: Math.max(12, Math.min(root.width - width - 12, defaultX + root.dragOffsetX))
        y: Math.max(12, Math.min(root.height - height - 12, defaultY + root.dragOffsetY))
        opacity: root.anim

        Behavior on height {
            NumberAnimation {
                duration: 150
                easing.type: Easing.OutCubic
            }
        }

        PopupSurface {
            // Drag anywhere on empty card chrome/header to reposition the launcher;
            // double-click snaps it back to the default centered position.
            MouseArea {
                anchors.fill: parent
                cursorShape: root.dragging ? Qt.ClosedHandCursor : Qt.ArrowCursor
                onPressed: mouse => {
                    const pt = mapToItem(root.contentItem, mouse.x, mouse.y);
                    root.dragging = true;
                    root.dragStartMouseX = pt.x;
                    root.dragStartMouseY = pt.y;
                    root.dragStartOffsetX = card.x - card.defaultX;
                    root.dragStartOffsetY = card.y - card.defaultY;
                }
                onPositionChanged: mouse => {
                    if (!root.dragging)
                        return;
                    const pt = mapToItem(root.contentItem, mouse.x, mouse.y);
                    root.dragOffsetX = root.dragStartOffsetX + (pt.x - root.dragStartMouseX);
                    root.dragOffsetY = root.dragStartOffsetY + (pt.y - root.dragStartMouseY);
                }
                onReleased: root.dragging = false
                onCanceled: root.dragging = false
                onDoubleClicked: {
                    root.dragOffsetX = 0;
                    root.dragOffsetY = 0;
                }
            }
            // ================= SEARCH MODE =================
            Column {
                anchors {
                    fill: parent
                    margins: 14
                }
                spacing: 10
                visible: !root.inSettings

                // Search input bar
                Item {
                    width: parent.width
                    height: 36

                    Text {
                        id: searchGlyph

                        anchors {
                            left: parent.left
                            leftMargin: 4
                            verticalCenter: parent.verticalCenter
                        }
                        color: Style.panelMutedColor
                        font {
                            family: Style.fontFamily
                            pixelSize: 15
                            weight: Style.fontWeight
                        }
                        renderType: Text.NativeRendering
                        text: "󰍉"
                    }

                    TextInput {
                        id: search

                        anchors {
                            left: searchGlyph.right
                            leftMargin: 10
                            right: busyHint.left
                            rightMargin: 8
                            top: parent.top
                            bottom: parent.bottom
                        }
                        color: Style.foregroundColor
                        clip: true
                        font {
                            family: Style.fontFamily
                            pixelSize: 14
                            weight: Style.fontWeight
                        }
                        selectionColor: Style.foregroundColor
                        selectedTextColor: "#000000"
                        verticalAlignment: TextInput.AlignVCenter
                        onTextChanged: {
                            root.selectedIndex = 0;
                            FileSearchService.search(text);
                        }

                        Keys.onPressed: event => {
                            if (event.key === Qt.Key_Down || (event.key === Qt.Key_N && (event.modifiers & Qt.ControlModifier))) {
                                root.moveSelection(1);
                                event.accepted = true;
                            } else if (event.key === Qt.Key_Up || (event.key === Qt.Key_P && (event.modifiers & Qt.ControlModifier))) {
                                root.moveSelection(-1);
                                event.accepted = true;
                            } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                                root.activateSelected();
                                event.accepted = true;
                            }
                        }
                    }

                    Text {
                        id: busyHint

                        anchors {
                            right: parent.right
                            rightMargin: 4
                            verticalCenter: parent.verticalCenter
                        }
                        color: Style.panelMutedColor
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.smallFontSize
                            weight: Style.fontWeight
                        }
                        renderType: Text.NativeRendering
                        text: FileSearchService.searching ? "…" : ""
                        visible: FileSearchService.searching
                    }

                    Rectangle {
                        anchors {
                            left: parent.left
                            right: parent.right
                            bottom: parent.bottom
                        }
                        height: 1
                        color: Style.panelBorderColor
                    }
                }

                // Quick settings pills when query is empty
                Flow {
                    id: settingsStrip

                    width: parent.width
                    spacing: 6
                    visible: !root.searching

                    Repeater {
                        model: root.settingCatalog

                        delegate: Rectangle {
                            id: settingChip

                            required property var modelData

                            height: 26
                            width: chipRow.implicitWidth + 16
                            radius: 6
                            color: chipHover.containsMouse
                                ? Qt.rgba(1, 1, 1, 0.14) : Qt.rgba(1, 1, 1, 0.06)
                            border {
                                color: Qt.rgba(1, 1, 1, 0.08)
                                width: 1
                            }

                            Row {
                                id: chipRow

                                anchors.centerIn: parent
                                spacing: 6

                                Text {
                                    anchors.verticalCenter: parent.verticalCenter
                                    color: Style.foregroundColor
                                    font {
                                        family: Style.fontFamily
                                        pixelSize: 12
                                        weight: Style.fontWeight
                                    }
                                    renderType: Text.NativeRendering
                                    text: settingChip.modelData.icon
                                }

                                Text {
                                    anchors.verticalCenter: parent.verticalCenter
                                    color: Style.foregroundColor
                                    font {
                                        family: Style.fontFamily
                                        pixelSize: 11
                                        weight: Style.fontWeight
                                    }
                                    renderType: Text.NativeRendering
                                    text: settingChip.modelData.shortLabel
                                }
                            }

                            MouseArea {
                                id: chipHover

                                anchors.fill: parent
                                cursorShape: Qt.PointingHandCursor
                                hoverEnabled: true
                                onClicked: BarModeService.settingsSection = settingChip.modelData.key
                            }
                        }
                    }
                }

                // Unified results list
                ListView {
                    id: entries

                    width: parent.width
                    height: Math.max(0, parent.height - 46 - (settingsStrip.visible ? settingsStrip.height + 10 : 0))
                    clip: true
                    spacing: 3
                    model: root.results

                    delegate: Rectangle {
                        id: resultRow

                        required property int index
                        required property var modelData

                        width: ListView.view.width
                        height: 40
                        radius: 8
                        color: index === root.selectedIndex
                            ? Qt.rgba(1, 1, 1, 0.12) : "transparent"

                        Text {
                            id: rowIcon

                            anchors {
                                left: parent.left
                                leftMargin: 10
                                verticalCenter: parent.verticalCenter
                            }
                            width: 20
                            horizontalAlignment: Text.AlignHCenter
                            color: index === root.selectedIndex
                                ? Style.foregroundColor : Style.panelMutedColor
                            font {
                                family: Style.fontFamily
                                pixelSize: 14
                                weight: Style.fontWeight
                            }
                            renderType: Text.NativeRendering
                            text: resultRow.modelData.icon
                        }

                        Column {
                            anchors {
                                left: rowIcon.right
                                leftMargin: 10
                                right: rowTag.left
                                rightMargin: 10
                                verticalCenter: parent.verticalCenter
                            }
                            spacing: 1

                            Text {
                                width: parent.width
                                color: Style.foregroundColor
                                elide: Text.ElideRight
                                font {
                                    family: Style.fontFamily
                                    pixelSize: Style.panelFontSize
                                    weight: Style.fontWeight
                                }
                                renderType: Text.NativeRendering
                                text: resultRow.modelData.name
                            }

                            Text {
                                width: parent.width
                                visible: text.length > 0
                                color: Style.panelMutedColor
                                elide: Text.ElideMiddle
                                font {
                                    family: Style.fontFamily
                                    pixelSize: 10
                                    weight: Style.fontWeight
                                }
                                renderType: Text.NativeRendering
                                text: resultRow.modelData.subtitle || ""
                            }
                        }

                        Text {
                            id: rowTag

                            anchors {
                                right: parent.right
                                rightMargin: 10
                                verticalCenter: parent.verticalCenter
                            }
                            color: Style.panelMutedColor
                            font {
                                family: Style.fontFamily
                                pixelSize: Style.smallFontSize
                                weight: Style.fontWeight
                            }
                            renderType: Text.NativeRendering
                            text: resultRow.modelData.tag || ""
                        }

                        MouseArea {
                            anchors.fill: parent
                            acceptedButtons: Qt.LeftButton | Qt.MiddleButton | Qt.RightButton
                            cursorShape: Qt.PointingHandCursor
                            hoverEnabled: true
                            onEntered: root.selectedIndex = resultRow.index
                            onClicked: event => {
                                const mode = event.button === Qt.RightButton
                                    ? "floating" : (event.button === Qt.MiddleButton
                                        ? "workspace" : "normal");
                                root.activateItem(resultRow.modelData, mode);
                            }
                        }
                    }

                    Text {
                        anchors.centerIn: parent
                        color: Style.panelMutedColor
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.panelFontSize
                            weight: Style.fontWeight
                        }
                        renderType: Text.NativeRendering
                        text: root.searching
                            ? (FileSearchService.searching ? "Searching..." : "No matches")
                            : "Type to search apps, files, or settings"
                        visible: root.results.length === 0
                    }
                }
            }

            // ================= INLINE SETTINGS MODE =================
            Item {
                anchors {
                    fill: parent
                    margins: 16
                }
                visible: root.inSettings

                // Header bar with Back to Search + Close
                Item {
                    id: settingsHeader

                    anchors {
                        left: parent.left
                        right: parent.right
                        top: parent.top
                    }
                    height: 30

                    Text {
                        id: backButton

                        anchors {
                            left: parent.left
                            verticalCenter: parent.verticalCenter
                        }
                        color: Style.panelMutedColor
                        font {
                            family: Style.fontFamily
                            pixelSize: 12
                            weight: Style.fontWeight
                        }
                        renderType: Text.NativeRendering
                        text: "← Search"

                        MouseArea {
                            anchors.fill: parent
                            anchors.margins: -6
                            cursorShape: Qt.PointingHandCursor
                            onClicked: root.handleEscape()
                        }
                    }

                    Text {
                        anchors.centerIn: parent
                        color: Style.foregroundColor
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.panelTitleFontSize
                            weight: Style.fontWeight
                        }
                        renderType: Text.NativeRendering
                        text: {
                            const found = root.settingCatalog.find(s => s.key === BarModeService.settingsSection);
                            return found ? found.name : "Settings";
                        }
                    }

                    Text {
                        anchors {
                            right: parent.right
                            verticalCenter: parent.verticalCenter
                        }
                        color: Style.panelMutedColor
                        font {
                            family: Style.fontFamily
                            pixelSize: 14
                            weight: Style.fontWeight
                        }
                        text: "×"

                        MouseArea {
                            anchors.fill: parent
                            anchors.margins: -8
                            cursorShape: Qt.PointingHandCursor
                            onClicked: BarModeService.closeIf("find")
                        }
                    }
                }

                // Inline section switcher pills
                Flow {
                    id: settingsTabs

                    anchors {
                        left: parent.left
                        right: parent.right
                        top: settingsHeader.bottom
                        topMargin: 10
                    }
                    spacing: 6

                    Repeater {
                        model: root.settingCatalog

                        delegate: Rectangle {
                            id: tabChip

                            required property var modelData

                            readonly property bool active: BarModeService.settingsSection === modelData.key

                            height: 26
                            width: tabRow.implicitWidth + 14
                            radius: 6
                            color: active
                                ? Qt.rgba(1, 1, 1, 0.16)
                                : (tabHover.containsMouse ? Qt.rgba(1, 1, 1, 0.10) : Qt.rgba(1, 1, 1, 0.04))

                            Row {
                                id: tabRow

                                anchors.centerIn: parent
                                spacing: 5

                                Text {
                                    anchors.verticalCenter: parent.verticalCenter
                                    color: tabChip.active ? Style.foregroundColor : Style.panelMutedColor
                                    font {
                                        family: Style.fontFamily
                                        pixelSize: 12
                                        weight: Style.fontWeight
                                    }
                                    renderType: Text.NativeRendering
                                    text: tabChip.modelData.icon
                                }

                                Text {
                                    anchors.verticalCenter: parent.verticalCenter
                                    color: tabChip.active ? Style.foregroundColor : Style.panelMutedColor
                                    font {
                                        family: Style.fontFamily
                                        pixelSize: 11
                                        weight: Style.fontWeight
                                    }
                                    renderType: Text.NativeRendering
                                    text: tabChip.modelData.shortLabel
                                }
                            }

                            MouseArea {
                                id: tabHover

                                anchors.fill: parent
                                cursorShape: Qt.PointingHandCursor
                                hoverEnabled: true
                                onClicked: BarModeService.settingsSection = tabChip.modelData.key
                            }
                        }
                    }
                }

                Rectangle {
                    id: settingsDivider

                    anchors {
                        left: parent.left
                        right: parent.right
                        top: settingsTabs.bottom
                        topMargin: 10
                    }
                    height: 1
                    color: Style.panelBorderColor
                }

                Flickable {
                    id: pageScroll

                    anchors {
                        left: parent.left
                        right: parent.right
                        top: settingsDivider.bottom
                        topMargin: 12
                        bottom: parent.bottom
                    }
                    boundsBehavior: Flickable.StopAtBounds
                    clip: true
                    contentWidth: width
                    contentHeight: pageLoader.height

                    Loader {
                        id: pageLoader

                        width: pageScroll.width
                        height: item ? item.implicitHeight : 0
                        onSourceComponentChanged: pageScroll.contentY = 0
                        sourceComponent: {
                            if (!root.inSettings)
                                return null;
                            switch (BarModeService.settingsSection) {
                            case "network": return networkPage;
                            case "bluetooth": return bluetoothPage;
                            case "sound": return soundPage;
                            case "display": return displayPage;
                            case "input": return inputPage;
                            case "power": return powerPage;
                            default: return soundPage;
                            }
                        }
                    }
                }
            }
        }
    }

    Component {
        id: networkPage

        SettingsNetworkSection {
            width: pageLoader.width
            panelVisible: root.shown && BarModeService.settingsSection === "network"
        }
    }

    Component {
        id: bluetoothPage

        SettingsBluetoothSection {
            width: pageLoader.width
            panelVisible: root.shown && BarModeService.settingsSection === "bluetooth"
        }
    }

    Component {
        id: soundPage

        SettingsAudioSection {
            width: pageLoader.width
        }
    }

    Component {
        id: displayPage

        SettingsDisplaySection {
            width: pageLoader.width
            panelVisible: root.shown && BarModeService.settingsSection === "display"
        }
    }

    Component {
        id: inputPage

        SettingsInputSection {
            width: pageLoader.width
        }
    }

    Component {
        id: powerPage

        SettingsPowerSection {
            width: pageLoader.width
        }
    }
}
