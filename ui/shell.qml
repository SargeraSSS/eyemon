import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Io
import "parts"

ShellRoot {
  id: root

  property bool fullscreen: true
  readonly property string focused: Hyprland.focusedMonitor ? Hyprland.focusedMonitor.name : ""
  property string beside: Quickshell.env("EYEMON_BESIDE") || ""
  readonly property var target: Quickshell.screens.find(s => s.name === prefs.monitor)
    || Quickshell.screens.find(s => s.name !== beside) || Quickshell.screens[0] || null
  readonly property bool playing: Hyprland.monitors.values.some(m => m && m.name !== (target ? target.name : "") && m.activeWorkspace && m.activeWorkspace.hasFullscreen)

  onFocusedChanged: if (!beside) beside = focused
  Component.onCompleted: if (!beside) beside = focused

  Settings { id: prefs }

  Service {
    id: link
    withHistory: true
  }

  Theme {
    id: paint
    statusColors: prefs.statusColors
    past: link.past ? 1 : 0
  }

  Chime {
    service: link
    allowed: prefs.sound && !Quickshell.env("EYEMON_QUIET")
  }

  IpcHandler {
    target: "eyemon"

    function quit(): void { Qt.callLater(Qt.quit) }
  }

  FloatingWindow {
    id: window

    title: "eyemon"
    color: paint.bg
    implicitWidth: 1280
    implicitHeight: 720
    minimumSize: Qt.size(320, 320)
    onVisibleChanged: gone.restart()
    onBackingWindowVisibleChanged: if (backingWindowVisible) place()

    function place() {
      if (root.target && screen !== root.target) screen = root.target
      fullscreen = root.fullscreen
      if (root.target && Quickshell.env("HYPRLAND_INSTANCE_SIGNATURE")) move.restart()
    }

    Stage {
      anchors.fill: parent
      theme: paint
      service: link
      settings: prefs
      running: window.backingWindowVisible
      fps: root.playing ? Math.min(10, prefs.fps) : prefs.fps
      extraCommands: {
        const list = Quickshell.screens.filter(s => root.target && s.name !== root.target.name)
          .map(s => ({ text: "Show on " + s.name, group: "setting", run: () => prefs.set("monitor", s.name) }))
        list.push({ text: root.fullscreen ? "Leave full screen" : "Full screen", key: "F11", run: () => root.fullscreen = !root.fullscreen })
        list.push({ text: "Quit", key: "Ctrl Q", run: () => Qt.quit() })
        return list
      }

      Shortcut {
        sequence: "Ctrl+Q"
        onActivated: Qt.quit()
      }

      Shortcut {
        sequence: "F11"
        onActivated: root.fullscreen = !root.fullscreen
      }
    }
  }

  Timer {
    id: move
    interval: 100
    onTriggered: Quickshell.execDetached(["hyprctl", "eval", `hl.dispatch(hl.dsp.window.move({ monitor = "${root.target.name}", follow = false, window = "pid:${Quickshell.processId}" }))`])
  }

  Timer {
    id: gone
    interval: 800
    onTriggered: if (!window.visible) Qt.quit()
  }

  onTargetChanged: if (window.backingWindowVisible) window.place()
  onFullscreenChanged: window.fullscreen = fullscreen
}
