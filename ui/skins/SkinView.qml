pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Window

Item {
    id: root

    property string skin: "eye"
    property var signals: ({})
    property string level: "calm"
    property point focusPoint: Qt.point(0, 0)
    property var hues: ({})
    property color background: "#101315"
    property color foreground: "#cacccc"
    property var statusColors: ({})
    property var distroIds: []
    property real burst: 0
    property real sleepy: 0
    property bool running: true
    property int maxFps: 30

    readonly property string iconFont: {
        const nerds = Qt.fontFamilies().filter(name => name.includes("Nerd Font"));
        return nerds.find(name => name === "JetBrainsMono Nerd Font") ?? nerds[0] ?? "";
    }
    readonly property string shown: skin === "distro" && !iconFont ? "ascii" : skin
    readonly property Mood mood: Mood {}
    readonly property bool pointerInside: hover.hovered
    property point pointer: Qt.point(0, 0)
    property real lastTick: 0
    readonly property bool lettered: shown !== "eye" && Math.min(width, height) >= 90
    readonly property color canvas: Qt.alpha(background, 1)

    function advance(dt) {
        root.mood.step(dt, root);
    }

    Timer {
        interval: 1000 / Math.max(root.maxFps, 1)
        repeat: true
        running: root.running && root.visible && root.Window.visibility !== Window.Hidden && root.Window.visibility !== Window.Minimized
        onRunningChanged: root.lastTick = Date.now()
        onTriggered: {
            const now = Date.now();
            root.advance(Math.min(Math.max(now - root.lastTick, 0) / 1000, 0.1));
            root.lastTick = now;
        }
    }

    HoverHandler {
        id: hover
        parent: root.Window.contentItem
        onPointChanged: {
            const at = root.mapFromItem(root.Window.contentItem, point.position.x, point.position.y);
            const reach = Math.max(root.width, root.height, 200) / 2;
            const x = (at.x - root.width / 2) / reach;
            const y = (root.height / 2 - at.y) / reach;
            const far = Math.max(Math.hypot(x, y), 1);
            root.pointer = Qt.point(x / far, y / far);
            root.mood.stillFor = 0;
        }
    }

    Loader {
        id: stage
        anchors.fill: parent
        sourceComponent: root.shown === "distro" ? logo : eye
    }

    Loader {
        anchors.fill: parent
        active: root.lettered
        sourceComponent: Ascii {
            view: root
            scene: stage
        }
    }

    Component {
        id: eye
        Eye {
            view: root
            mood: root.mood
            texel: root.lettered ? 2 : 1
        }
    }

    Component {
        id: logo
        Logo {
            view: root
            mood: root.mood
            orbits: root.lettered ? 1 : 0
        }
    }
}
