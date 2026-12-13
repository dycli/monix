pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland

PanelWindow {
    id: root

    required property Item anchorItem
    required property string screenName
    required property var layoutWindow

    property int popupLeft: 0
    readonly property int layoutPopupTop: Style.popupGap + menu.y + layoutItem.y
    readonly property var anchorWindow: anchorItem ? anchorItem.QsWindow.window : null

    function dispatch(luaDispatcher: string): void {
        Hyprland.dispatch(luaDispatcher);
        BarModeService.closeIf("view");
    }

    function toggleFloatAll(): void {
        const monitor = JSON.stringify(screenName);
        dispatch("function() "
            + "local ws = hl.get_active_workspace(" + monitor + "); "
            + "if not ws then return end; "
            + "local windows = ws:get_windows(); "
            + "local should_float = false; "
            + "for _, window in ipairs(windows) do "
            + "if not window.floating then should_float = true; break end end; "
            + "local action = should_float and 'enable' or 'disable'; "
            + "for _, window in ipairs(windows) do "
            + "hl.dispatch(hl.dsp.window.float({ action = action, window = window })) "
            + "end end");
    }

    color: "transparent"
    implicitWidth: 250
    implicitHeight: menu.implicitHeight + 10
    screen: anchorWindow ? anchorWindow.screen : null
    visible: BarModeService.isOpen("view", screenName)

    anchors {
        top: true
        left: true
    }
    margins {
        left: popupLeft
        top: Style.popupGap
    }
    exclusiveZone: 0

    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "kestrel:popout"
    WlrLayershell.keyboardFocus: root.visible
        ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

    onVisibleChanged: {
        if (visible) {
            if (anchorWindow)
                popupLeft = Math.round(anchorWindow.itemPosition(anchorItem).x);
        } else if (BarModeService.isOpen("view", screenName)) {
            BarModeService.closeIf("view");
        }
    }

    Shortcut {
        enabled: root.visible
        sequence: "Escape"
        onActivated: BarModeService.closeIf("view")
    }

    HyprlandFocusGrab {
        active: root.visible
        windows: root.anchorWindow
            ? [root, root.layoutWindow, root.anchorWindow]
            : [root, root.layoutWindow]
        onCleared: BarModeService.closeIf("view")
    }

    PopupSurface {
        Column {
            id: menu

            anchors {
                left: parent.left
                right: parent.right
                top: parent.top
                margins: 5
            }
            spacing: 2

            MenuItem {
                width: parent.width
                label: "Float All"
                onHoveredChanged: if (hovered) BarModeService.hideSubMode("view")
                onActivated: root.toggleFloatAll()
            }

            MenuItem {
                id: layoutItem

                width: parent.width
                label: "Layout"
                detail: "›"
                onHoveredChanged: if (hovered) BarModeService.showSubMode("view", "layout", root.screenName)
                onActivated: BarModeService.showSubMode("view", "layout", root.screenName)
            }

            Rectangle {
                width: parent.width
                height: 1
                color: Style.panelBorderColor
            }

            MenuItem {
                width: parent.width
                label: "Overview"
                onHoveredChanged: if (hovered) BarModeService.hideSubMode("view")
                onActivated: BarModeService.closeIf("view")
            }

            MenuItem {
                width: parent.width
                label: "Magic Workspace"
                onHoveredChanged: if (hovered) BarModeService.hideSubMode("view")
                onActivated: root.dispatch(
                    "hl.dsp.workspace.toggle_special('magic')")
            }
        }
    }
}
