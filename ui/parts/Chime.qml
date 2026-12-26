import Quickshell
import Quickshell.Io

Scope {
  id: root

  required property var service
  property bool allowed: false
  readonly property var shown: service.state
  readonly property int height: shown && !service.past ? ["calm", "alert", "down", "critical"].indexOf(shown.level) : 0
  property int before: 0

  onHeightChanged: {
    if (height > before && allowed && !shown.muted) player.running = true
    before = height
  }

  Process {
    id: player
    command: ["canberra-gtk-play", "-i", root.height > 1 ? "dialog-error" : "dialog-warning"]
  }
}
