pragma ComponentBehavior: Bound

import Quickshell
import QtQuick
import Quickshell.Hyprland
import Quickshell.Wayland

Variants {
    model: Quickshell.screens

    delegate: PanelWindow {
        id: window

        required property var modelData

        readonly property int barHeight: Style.barHeight
        readonly property bool menuBarOpen: BarModeService.isMenuBarOpen(modelData.name)
        readonly property bool railOverlapsWorkspaces: rightRail.visible
            && rightRail.x < workspaceGroup.x + workspaceGroup.width + Style.barItemGap

        function switchMenu(menu: string): void {
            if (!window.menuBarOpen || BarModeService.isOpen(menu, window.modelData.name))
                return;
            BarModeService.open(menu, window.modelData.name, false);
        }

        function closeMenuBar(): void {
            BarModeService.close();
        }

        screen: modelData
        color: "transparent"
        implicitHeight: barHeight
        exclusiveZone: implicitHeight

        anchors {
            top: true
            left: true
            right: true
        }

        WlrLayershell.layer: WlrLayer.Top
        WlrLayershell.namespace: "kestrel:bar"
        WlrLayershell.keyboardFocus: BarModeService.wantsKeyboard
            && BarModeService.isActive(window.modelData.name)
            ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

        HyprlandFocusGrab {
            active: rightRail.ownsMode
            windows: [window]
            onCleared: BarModeService.close()
        }

        TapHandler {
            enabled: BarModeService.isActive(window.modelData.name)
            acceptedButtons: Qt.LeftButton | Qt.MiddleButton | Qt.RightButton
            onTapped: eventPoint => {
                const point = rightRail.mapFromItem(window.contentItem,
                    eventPoint.position.x, eventPoint.position.y);
                if (!rightRail.contains(point))
                    BarModeService.close();
            }
        }

        MouseArea {
            anchors.fill: parent
            enabled: window.menuBarOpen
            onClicked: window.closeMenuBar()
        }

        LeftRail {
            id: leftRail

            anchors {
                left: parent.left
                leftMargin: 12
                verticalCenter: parent.verticalCenter
            }
            onSystemMenuToggleRequested: BarModeService.toggle("system", window.modelData.name, false)
            onFindMenuToggleRequested: BarModeService.toggle("find", window.modelData.name, false)
            onEditMenuToggleRequested: BarModeService.toggle("edit", window.modelData.name, false)
            onViewMenuToggleRequested: BarModeService.toggle("view", window.modelData.name, false)
            onToolsMenuToggleRequested: BarModeService.toggle("tools", window.modelData.name, false)
            onMenuHovered: menu => window.switchMenu(menu)
        }

        SystemMenuPopout {
            anchorItem: leftRail.systemMenuAnchor
            screenName: window.modelData.name
        }

        FindPopout {
            anchorItem: leftRail.findMenuAnchor
            screenName: window.modelData.name
        }

        EditPopout {
            id: editPopout

            anchorItem: leftRail.editMenuAnchor
            clipboardWindow: clipboardPopout
            emojiWindow: emojiPopout
            screenName: window.modelData.name
        }

        ClipboardPopout {
            id: clipboardPopout

            popupLeft: editPopout.popupLeft + editPopout.implicitWidth + Style.popupGap
            popupTop: editPopout.clipboardPopupTop
            screenName: window.modelData.name
            targetScreen: window.modelData
        }

        EmojiPopout {
            id: emojiPopout

            popupLeft: editPopout.popupLeft + editPopout.implicitWidth + Style.popupGap
            popupTop: editPopout.emojiPopupTop
            screenName: window.modelData.name
            targetScreen: window.modelData
        }

        ViewPopout {
            id: viewPopout

            anchorItem: leftRail.viewMenuAnchor
            layoutWindow: layoutPopout
            screenName: window.modelData.name
        }

        LayoutPopout {
            id: layoutPopout

            popupLeft: viewPopout.popupLeft + viewPopout.implicitWidth + Style.popupGap
            popupTop: viewPopout.layoutPopupTop
            screenName: window.modelData.name
            targetScreen: window.modelData
        }

        ToolsPopout {
            anchorItem: leftRail.toolsMenuAnchor
            screenName: window.modelData.name
        }

        Row {
            id: workspaceGroup

            anchors {
                horizontalCenter: parent.horizontalCenter
                verticalCenter: parent.verticalCenter
            }
            visible: !tickerLane.overlaps(workspaceGroup) && !window.railOverlapsWorkspaces

            Workspaces {
                screenName: window.modelData.name
            }
        }

        RightRail {
            id: rightRail

            anchors {
                right: parent.right
                rightMargin: 12
                verticalCenter: parent.verticalCenter
            }
            maximumWidth: Math.max(0, window.width - workspaceGroup.width - 48)
            screenName: window.modelData.name
        }

        Item {
            id: tickerLane

            function overlaps(item: Item): bool {
                if (!notificationTicker.visible)
                    return false;

                const contentLeft = x + notificationTicker.contentLeft;
                const contentRight = x + notificationTicker.contentRight;
                return contentLeft < item.x + item.width && contentRight > item.x;
            }

            anchors {
                left: leftRail.right
                leftMargin: Style.barItemGap
                right: rightRail.left
                rightMargin: Style.barItemGap
                top: parent.top
                bottom: parent.bottom
            }
            clip: true

            NotificationTicker {
                id: notificationTicker

                anchors.fill: parent
                screenName: window.modelData.name
            }
        }

    }
}
