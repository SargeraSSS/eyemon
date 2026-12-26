import QtQuick
import Quickshell
import Quickshell.Io
import "color.js" as Colors

Scope {
  id: root

  property bool statusColors: true
  property real past: 0
  property var backdrop: null
  property string dir: Quickshell.env("HOME") + "/.local/state/omarchy/current"
  readonly property string sans: {
    const have = Qt.fontFamilies()
    return ["Inter", "Adwaita Sans", "Geist", "Noto Sans"].find(f => have.includes(f)) || "sans-serif"
  }

  property var palette: Colors.palette("")
  readonly property bool light: palette.light
  readonly property color ground: backdrop || Qt.color(palette.bg)
  readonly property color night: Colors.fromOklch(light ? 0.9 : 0.215, 0.028, 275)
  readonly property color bg: mix(ground, night, past)
  readonly property color fg: mix(Qt.color(palette.fg), night, past * 0.12)
  readonly property color dim: palette.dim
  readonly property color faint: palette.faint
  readonly property color line: mix(bg, fg, 0.13)
  readonly property var hues: ({
    cpu: aged(palette.hues.cpu),
    gpu: aged(palette.hues.gpu),
    mem: aged(palette.hues.mem),
    net: aged(palette.hues.net),
    eye: aged(palette.hues.eye)
  })
  readonly property var status: statusColors
    ? ({ alert: palette.status.alert, critical: palette.status.critical, down: palette.status.down })
    : ({ alert: palette.fg, critical: palette.fg, down: palette.dim })

  Behavior on past { NumberAnimation { duration: 420; easing.type: Easing.OutCubic } }

  function mix(a, b, t) {
    return Qt.rgba(a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t, a.b + (b.b - a.b) * t, a.a + (b.a - a.a) * t)
  }

  function alpha(c, a) {
    return Qt.rgba(c.r, c.g, c.b, a)
  }

  function aged(c) {
    return mix(Qt.color(c), Qt.color(palette.dim), past * 0.6)
  }

  function level(name, calm) {
    return status[name] || calm
  }

  function reload() {
    colors.reload()
  }

  FileView {
    id: colors
    path: root.dir + "/theme/colors.toml"
    printErrors: false
    watchChanges: true
    onFileChanged: reload()
    onLoaded: root.palette = Colors.palette(text())
  }

  FileView {
    path: root.dir + "/theme.name"
    printErrors: false
    watchChanges: true
    onFileChanged: settle.restart()
  }

  Timer {
    id: settle
    interval: 300
    onTriggered: colors.reload()
  }
}
