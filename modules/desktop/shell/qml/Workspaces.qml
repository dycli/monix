pragma ComponentBehavior: Bound

import QtQuick
import Quickshell.Hyprland

Row {
    id: root

    required property string screenName
    property color foregroundColor: Style.foregroundColor
    property color inactiveColor: Style.inactiveWorkspaceColor
    property bool revealActive: true
    property int revealTrigger: 0
    property int revealBaseDelay: 0
    property int revealStepDelay: 32

    spacing: 0

    readonly property int activeWorkspaceId: {
        const monitors = Hyprland.monitors?.values || [];
        const monitor = monitors.find(candidate => candidate.name === screenName);
        return monitor?.activeWorkspace?.id || Hyprland.focusedWorkspace?.id || 1;
    }

    readonly property var workspaceIds: {
        const ids = [];
        const workspaces = Hyprland.workspaces?.values || [];

        for (const workspace of workspaces) {
            if (workspace.id > 0 && workspace.monitor?.name === root.screenName
                    && !ids.includes(workspace.id))
                ids.push(workspace.id);
        }

        if (root.activeWorkspaceId > 0 && !ids.includes(root.activeWorkspaceId))
            ids.push(root.activeWorkspaceId);

        return ids.sort((left, right) => left - right);
    }

    Repeater {
        model: root.workspaceIds

        delegate: Rectangle {
            id: workspace

            required property int index
            required property int modelData

            readonly property int revIndex: Math.max(0, root.workspaceIds.length - 1 - index)
            readonly property int workspaceId: modelData
            readonly property var hyprlandWorkspace: {
                const workspaces = Hyprland.workspaces?.values || [];
                return workspaces.find(candidate => candidate.id === workspaceId) || null;
            }
            readonly property bool active: workspaceId === root.activeWorkspaceId
            readonly property bool urgent: !active && (hyprlandWorkspace?.urgent || false)

            width: 28
            height: 24
            color: "transparent"

            GlyphReveal {
                anchors.fill: parent
                active: root.revealActive
                trigger: root.revealTrigger
                startDelay: root.revealBaseDelay + workspace.revIndex * root.revealStepDelay
                duration: 80
                seed: workspace.workspaceId
                glyphColor: workspace.active ? root.foregroundColor : root.inactiveColor
                glyphPixelSize: 13
                glyphPool: "▲▼◆◇⬡⬢●■★✦"

                Rectangle {
                    id: attentionHalo

                    anchors.centerIn: parent
                    width: 20
                    height: width
                    radius: width / 2
                    color: "transparent"
                    border {
                        color: root.foregroundColor
                        width: 1
                    }
                    opacity: 1
                    visible: workspace.urgent

                    SequentialAnimation on opacity {
                        loops: Animation.Infinite
                        paused: !workspace.urgent

                        NumberAnimation {
                            to: 0.2
                            duration: 360
                            easing.type: Easing.InOutSine
                        }
                        NumberAnimation {
                            to: 1
                            duration: 360
                            easing.type: Easing.InOutSine
                        }
                        PauseAnimation { duration: 520 }
                    }
                }

                Canvas {
                    id: workspaceShape

                    width: 14
                    height: width
                    anchors.centerIn: parent
                    antialiasing: true

                    onPaint: {
                        const context = getContext("2d");
                        const inset = 1;
                        const center = width / 2;
                        const radius = center - inset;

                        context.reset();
                        context.fillStyle = workspace.active
                            ? root.foregroundColor : root.inactiveColor;
                        context.beginPath();

                        if (workspace.workspaceId === 1) {
                            context.arc(center, center, radius, 0, Math.PI * 2);
                        } else if (workspace.workspaceId === 2) {
                            const thickness = 5;
                            context.moveTo(inset, height - inset);
                            context.lineTo(inset + thickness, height - inset);
                            context.lineTo(width - inset, inset);
                            context.lineTo(width - inset - thickness, inset);
                            context.closePath();
                        } else {
                            const sides = workspace.workspaceId;
                            const points = [];
                            let minimumX = width;
                            let maximumX = 0;
                            let minimumY = height;
                            let maximumY = 0;

                            for (let side = 0; side < sides; side++) {
                                const angle = -Math.PI / 2 + side * Math.PI * 2 / sides;
                                const x = center + radius * Math.cos(angle);
                                const y = center + radius * Math.sin(angle);
                                points.push({ x, y });
                                minimumX = Math.min(minimumX, x);
                                maximumX = Math.max(maximumX, x);
                                minimumY = Math.min(minimumY, y);
                                maximumY = Math.max(maximumY, y);
                            }

                            const boundsCenterX = (minimumX + maximumX) / 2;
                            const boundsCenterY = (minimumY + maximumY) / 2;
                            const shapeScale = (height - inset * 2) / (maximumY - minimumY);
                            for (let side = 0; side < points.length; side++) {
                                const x = center + (points[side].x - boundsCenterX) * shapeScale;
                                const y = center + (points[side].y - boundsCenterY) * shapeScale;
                                if (side === 0)
                                    context.moveTo(x, y);
                                else
                                    context.lineTo(x, y);
                            }
                            context.closePath();
                        }

                        context.fill();
                    }
                }
            }

            onActiveChanged: workspaceShape.requestPaint()

            Connections {
                target: root
                function onForegroundColorChanged(): void { workspaceShape.requestPaint(); }
                function onInactiveColorChanged(): void { workspaceShape.requestPaint(); }
            }

            MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: Hyprland.dispatch("hl.dsp.focus({ workspace = " + workspace.workspaceId + " })")
            }
        }
    }
}
