import QtQuick
import "../skins"

SkinView {
  id: root

  required property var theme
  required property var service
  required property var settings
  property bool idle: false
  readonly property var shown: service.state

  skin: settings.skin
  signals: shown ? shown.signals : null
  level: shown ? shown.level : "calm"
  hues: theme.hues
  background: theme.bg
  foreground: theme.fg
  statusColors: theme.status
  distroIds: service.distroIds
  sleepy: service.missing || idle ? 1 : 0

  property string before: "calm"
  onLevelChanged: {
    if (level === "calm" && before !== "calm" && !service.past) relief.restart()
    before = level
  }

  Behavior on sleepy { NumberAnimation { duration: 1200; easing.type: Easing.InOutQuad } }

  NumberAnimation {
    id: relief
    target: root
    property: "burst"
    from: 1
    to: 0
    duration: 1800
    easing.type: Easing.OutCubic
  }
}
