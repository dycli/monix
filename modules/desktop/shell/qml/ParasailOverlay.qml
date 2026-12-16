pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland

Variants {
    model: Quickshell.screens

    delegate: PanelWindow {
        id: window

        required property var modelData

        readonly property bool isFocusedScreen: OsdService.focusedScreenName === modelData.name
            || OsdService.focusedScreenName === ""
        readonly property bool showConfirmChip: ParasailState.active
            && isFocusedScreen
            && ParasailState.pendingConfirm !== null
        readonly property bool showSteerChip: ParasailState.active
            && isFocusedScreen
            && !showConfirmChip
            && ParasailState.steerPromptOpen
        readonly property bool chipInteractive: showConfirmChip || showSteerChip

        screen: modelData
        color: "transparent"
        exclusiveZone: 0
        visible: ParasailState.active || edgeGlow.opacity > 0.005

        anchors {
            top: true
            bottom: true
            left: true
            right: true
        }

        WlrLayershell.namespace: "parasail-overlay"
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.keyboardFocus: window.chipInteractive
            ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

        // Full-screen overlay stays 100% click-through except when a transient
        // confirmation or text-steer chip is visible on the focused screen.
        mask: Region {
            item: window.showConfirmChip
                ? confirmChip
                : (window.showSteerChip ? steerChip : null)
        }

        HyprlandFocusGrab {
            active: window.showSteerChip
            windows: [window]
            onCleared: ParasailState.closeSteerPrompt()
        }

        Timer {
            id: steerFocusTimer

            interval: 0
            onTriggered: steerInput.forceActiveFocus()
        }

        onShowSteerChipChanged: {
            if (showSteerChip) {
                steerInput.text = "";
                steerFocusTimer.start();
            }
        }

        Shortcut {
            enabled: window.showConfirmChip
            context: Qt.ApplicationShortcut
            sequence: "Return"
            onActivated: ParasailState.confirmAction()
        }

        Shortcut {
            enabled: window.showConfirmChip
            context: Qt.ApplicationShortcut
            sequence: "Enter"
            onActivated: ParasailState.confirmAction()
        }

        Shortcut {
            enabled: window.showConfirmChip
            context: Qt.ApplicationShortcut
            sequence: "Escape"
            onActivated: ParasailState.cancelAction()
        }

        Shortcut {
            enabled: window.showSteerChip
            context: Qt.ApplicationShortcut
            sequence: "Escape"
            onActivated: {
                steerInput.text = "";
                ParasailState.closeSteerPrompt();
            }
        }

        // Subtle 2px translucent screen-edge glow matching Guide / Drive / Paused state.
        Item {
            id: edgeGlow

            anchors.fill: parent
            opacity: ParasailState.active ? 0.24 : 0.0

            Behavior on opacity {
                NumberAnimation { duration: 200; easing.type: Easing.InOutQuad }
            }

            Rectangle {
                anchors {
                    top: parent.top
                    left: parent.left
                    right: parent.right
                }
                height: 2
                color: ParasailState.accentColor

                Behavior on color {
                    ColorAnimation { duration: 200 }
                }
            }

            Rectangle {
                anchors {
                    bottom: parent.bottom
                    left: parent.left
                    right: parent.right
                }
                height: 2
                color: ParasailState.accentColor

                Behavior on color {
                    ColorAnimation { duration: 200 }
                }
            }

            Rectangle {
                anchors {
                    top: parent.top
                    bottom: parent.bottom
                    left: parent.left
                }
                width: 2
                color: ParasailState.accentColor

                Behavior on color {
                    ColorAnimation { duration: 200 }
                }
            }

            Rectangle {
                anchors {
                    top: parent.top
                    bottom: parent.bottom
                    right: parent.right
                }
                width: 2
                color: ParasailState.accentColor

                Behavior on color {
                    ColorAnimation { duration: 200 }
                }
            }
        }

        // Feather-light click-through annotations drawn only when items are present.
        Canvas {
            id: annotationCanvas

            anchors.fill: parent
            visible: ParasailState.active && ParasailState.annotations.length > 0

            Connections {
                target: ParasailState
                function onAnnotationsChanged(): void {
                    annotationCanvas.requestPaint();
                }
                function onAccentColorChanged(): void {
                    annotationCanvas.requestPaint();
                }
            }

            onWidthChanged: if (visible) requestPaint()
            onHeightChanged: if (visible) requestPaint()
            onVisibleChanged: if (visible) requestPaint()

            function drawRoundedRect(ctx, rx, ry, rw, rh, radius): void {
                const r = Math.min(radius, rw / 2, rh / 2);
                ctx.beginPath();
                ctx.moveTo(rx + r, ry);
                ctx.lineTo(rx + rw - r, ry);
                ctx.arcTo(rx + rw, ry, rx + rw, ry + r, r);
                ctx.lineTo(rx + rw, ry + rh - r);
                ctx.arcTo(rx + rw, ry + rh, rx + rw - r, ry + rh, r);
                ctx.lineTo(rx + r, ry + rh);
                ctx.arcTo(rx, ry + rh, rx, ry + rh - r, r);
                ctx.lineTo(rx, ry + r);
                ctx.arcTo(rx, ry, rx + r, ry, r);
                ctx.closePath();
            }

            function drawLabelPill(ctx, text, anchorX, anchorY, strokeColor): void {
                if (!text || text.length === 0)
                    return;
                ctx.save();
                ctx.font = "500 12px \"" + Style.fontFamily + "\"";
                const metrics = ctx.measureText(text);
                const padX = 8;
                const pillW = metrics.width + padX * 2;
                const pillH = 22;
                const clampedX = Math.max(8, Math.min(width - pillW - 8, anchorX));
                const clampedY = Math.max(Style.barHeight + 6, Math.min(height - pillH - 8, anchorY));

                drawRoundedRect(ctx, clampedX, clampedY, pillW, pillH, 6);
                ctx.fillStyle = "rgba(21, 21, 21, 0.86)";
                ctx.fill();
                ctx.lineWidth = 1;
                ctx.strokeStyle = strokeColor;
                ctx.stroke();

                ctx.fillStyle = "#ffffff";
                ctx.textBaseline = "middle";
                ctx.fillText(text, clampedX + padX, clampedY + pillH / 2);
                ctx.restore();
            }

            onPaint: {
                const ctx = getContext("2d");
                ctx.clearRect(0, 0, width, height);

                const items = ParasailState.annotations;
                if (!items || items.length === 0)
                    return;

                for (let i = 0; i < items.length; i++) {
                    const item = items[i];
                    if (!item || typeof item.kind !== "string")
                        continue;

                    const color = (typeof item.color === "string" && item.color.length > 0)
                        ? item.color
                        : String(ParasailState.accentColor);
                    const label = typeof item.label === "string" ? item.label : "";
                    const x = Number(item.x || 0) * width;
                    const y = Number(item.y || 0) * height;

                    ctx.save();
                    ctx.strokeStyle = color;
                    ctx.fillStyle = color;
                    ctx.lineWidth = 2.2;
                    ctx.lineCap = "round";
                    ctx.lineJoin = "round";

                    if (item.kind === "circle") {
                        const r = (item.w && Number(item.w) > 0 ? Number(item.w) : 0.03)
                            * Math.min(width, height);
                        ctx.beginPath();
                        ctx.arc(x, y, r, 0, Math.PI * 2);
                        ctx.globalAlpha = 0.1;
                        ctx.fill();
                        ctx.globalAlpha = 0.92;
                        ctx.stroke();
                        ctx.restore();
                        drawLabelPill(ctx, label, x - 24, y - r - 28, color);
                    } else if (item.kind === "box") {
                        const bw = (item.w && Number(item.w) > 0 ? Number(item.w) : 0.08) * width;
                        const bh = (item.h && Number(item.h) > 0 ? Number(item.h) : 0.05) * height;
                        drawRoundedRect(ctx, x, y, bw, bh, 6);
                        ctx.globalAlpha = 0.08;
                        ctx.fill();
                        ctx.globalAlpha = 0.92;
                        ctx.stroke();
                        ctx.restore();
                        drawLabelPill(ctx, label, x, y - 28, color);
                    } else if (item.kind === "arrow") {
                        const x2 = Number(item.x2 !== undefined ? item.x2 : item.x || 0) * width;
                        const y2 = Number(item.y2 !== undefined ? item.y2 : item.y || 0) * height;
                        const angle = Math.atan2(y2 - y, x2 - x);
                        const headLen = 11;

                        ctx.globalAlpha = 0.92;
                        ctx.beginPath();
                        ctx.moveTo(x, y);
                        ctx.lineTo(x2, y2);
                        ctx.stroke();

                        ctx.beginPath();
                        ctx.moveTo(x2, y2);
                        ctx.lineTo(
                            x2 - headLen * Math.cos(angle - Math.PI / 6),
                            y2 - headLen * Math.sin(angle - Math.PI / 6)
                        );
                        ctx.lineTo(
                            x2 - headLen * Math.cos(angle + Math.PI / 6),
                            y2 - headLen * Math.sin(angle + Math.PI / 6)
                        );
                        ctx.closePath();
                        ctx.fill();
                        ctx.restore();
                        drawLabelPill(ctx, label, x, y - 26, color);
                    } else if (item.kind === "label") {
                        ctx.restore();
                        drawLabelPill(ctx, label, x, y, color);
                    } else {
                        ctx.restore();
                    }
                }
            }
        }

        // Transient inline text-steer input chip (only when steerPromptOpen === true).
        Rectangle {
            id: steerChip

            anchors {
                horizontalCenter: parent.horizontalCenter
                top: parent.top
                topMargin: Style.barHeight + 10
            }
            width: Math.min(420, parent.width - 48)
            height: 34
            radius: 10
            antialiasing: true
            color: "#d9151515"
            border.width: 1
            border.color: Qt.rgba(
                ParasailState.accentColor.r,
                ParasailState.accentColor.g,
                ParasailState.accentColor.b,
                0.45
            )
            visible: window.showSteerChip

            Row {
                anchors {
                    fill: parent
                    leftMargin: 12
                    rightMargin: 12
                }
                spacing: 10

                Rectangle {
                    anchors.verticalCenter: parent.verticalCenter
                    width: 6
                    height: 6
                    radius: 3
                    color: ParasailState.accentColor
                }

                Item {
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width - 16
                    height: parent.height

                    Text {
                        anchors {
                            left: parent.left
                            verticalCenter: parent.verticalCenter
                        }
                        color: Style.panelMutedColor
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.panelFontSize
                            weight: Style.fontWeight
                        }
                        renderType: Text.NativeRendering
                        text: "Ask Parasail…"
                        visible: steerInput.text.length === 0
                    }

                    TextInput {
                        id: steerInput

                        anchors.fill: parent
                        verticalAlignment: TextInput.AlignVCenter
                        color: Style.foregroundColor
                        selectionColor: ParasailState.accentColor
                        selectedTextColor: "#151515"
                        clip: true
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.panelFontSize
                            weight: Style.fontWeight
                        }
                        Keys.onReturnPressed: {
                            const query = text;
                            text = "";
                            ParasailState.sendTextSteer(query);
                        }
                        Keys.onEnterPressed: {
                            const query = text;
                            text = "";
                            ParasailState.sendTextSteer(query);
                        }
                        Keys.onEscapePressed: {
                            text = "";
                            ParasailState.closeSteerPrompt();
                        }
                    }
                }
            }
        }

        // Transient inline confirmation chip (only when a destructive action needs approval).
        Rectangle {
            id: confirmChip

            anchors {
                horizontalCenter: parent.horizontalCenter
                top: parent.top
                topMargin: Style.barHeight + 10
            }
            width: Math.min(parent.width - 48, confirmRow.implicitWidth + 24)
            height: 36
            radius: 10
            antialiasing: true
            color: "#e6151515"
            border.width: 1
            border.color: "#80E8A44C"
            visible: window.showConfirmChip

            Row {
                id: confirmRow

                anchors.centerIn: parent
                spacing: 10

                Rectangle {
                    anchors.verticalCenter: parent.verticalCenter
                    width: 6
                    height: 6
                    radius: 3
                    color: "#E8A44C"
                }

                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    width: Math.min(implicitWidth, Math.max(120, window.width - 280))
                    elide: Text.ElideRight
                    color: Style.foregroundColor
                    font {
                        family: Style.fontFamily
                        pixelSize: Style.panelFontSize
                        weight: Style.fontWeight
                    }
                    renderType: Text.NativeRendering
                    text: {
                        const req = ParasailState.pendingConfirm;
                        if (!req)
                            return "";
                        return req.reason && req.reason.length > 0
                            ? req.action + " — " + req.reason
                            : req.action;
                    }
                }

                Rectangle {
                    anchors.verticalCenter: parent.verticalCenter
                    width: confirmLabel.implicitWidth + 16
                    height: 24
                    radius: 6
                    color: confirmArea.containsMouse ? "#4dE8A44C" : "#33E8A44C"
                    border.width: 1
                    border.color: "#99E8A44C"

                    Text {
                        id: confirmLabel

                        anchors.centerIn: parent
                        color: "#ffffff"
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.textFontSize
                            weight: Style.fontWeight
                        }
                        renderType: Text.NativeRendering
                        text: "Confirm"
                    }

                    MouseArea {
                        id: confirmArea

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: ParasailState.confirmAction()
                    }
                }

                Rectangle {
                    anchors.verticalCenter: parent.verticalCenter
                    width: cancelLabel.implicitWidth + 16
                    height: 24
                    radius: 6
                    color: cancelArea.containsMouse ? "#33ffffff" : "#1affffff"
                    border.width: 1
                    border.color: "#33ffffff"

                    Text {
                        id: cancelLabel

                        anchors.centerIn: parent
                        color: Style.panelMutedColor
                        font {
                            family: Style.fontFamily
                            pixelSize: Style.textFontSize
                            weight: Style.fontWeight
                        }
                        renderType: Text.NativeRendering
                        text: "Cancel"
                    }

                    MouseArea {
                        id: cancelArea

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: ParasailState.cancelAction()
                    }
                }
            }
        }
    }
}
