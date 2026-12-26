import QtQuick
import "arrangement.js" as Arrangement
import "format.js" as Format

Item {
  id: root

  required property var theme
  required property var service
  property real body: 13
  readonly property var replay: service.replay
  readonly property real from: replay ? replay.from : Math.min(service.now - 300000, Math.max(service.now - service.hour, service.oldest))
  readonly property real to: replay ? replay.to : service.now
  readonly property real at: service.past ? service.cursor : to
  readonly property real trackH: height - body * 1.5

  readonly property var load: {
    const s = service.seriesOf("cpu_total")
    return s ? s.points : []
  }

  function px(t) {
    return Arrangement.clamp((t - from) / (to - from), 0, 1) * width
  }

  function go(x) {
    service.seek(x >= width - 3 && !replay ? 0 : from + Arrangement.clamp(x / width, 0, 1) * (to - from))
  }

  Chart {
    theme: root.theme
    width: parent.width
    height: root.trackH
    hue: root.theme.mix(root.theme.dim, root.theme.hues.cpu, 0.35)
    points: root.load
    revision: root.service.revision
    from: root.from
    to: root.to
    least: 30
    body: 1
    weight: 1
    opacity: 0.75
  }

  Rectangle {
    y: root.trackH
    width: parent.width
    height: 1
    color: root.theme.line
  }

  Rectangle {
    visible: root.service.past
    x: root.px(root.at)
    width: parent.width - x
    height: root.trackH + 1
    color: root.theme.alpha(root.theme.bg, 0.78)
  }

  Repeater {
    model: root.service.incidents.filter(i => i && (i.until || root.to) >= root.from && i.at <= root.to)

    Rectangle {
      required property var modelData
      x: root.px(modelData.at)
      y: root.trackH - 1
      width: Math.max(4, root.px(modelData.until || root.to) - x)
      height: 3
      radius: 1.5
      color: root.theme.level(modelData.level, root.theme.fg)
    }
  }

  Repeater {
    model: {
      if (!(root.to > root.from) || root.to - root.from > root.service.hour * 24) return []
      const steps = [60000, 300000, 600000, 900000, 1800000]
      const step = steps.find(s => (root.to - root.from) / s * root.body * 5 < root.width) || 3600000
      const out = []
      for (let t = Math.ceil(root.from / step) * step; t < root.to; t += step) out.push(t)
      return out
    }

    Label {
      required property var modelData
      theme: root.theme
      size: root.body * 0.85
      color: root.theme.faint
      x: root.px(modelData) - implicitWidth / 2
      y: root.trackH + root.body * 0.35
      opacity: Arrangement.ramp(0, root.body, Math.min(x, root.width - x - implicitWidth - nowLabel.implicitWidth))
      text: Format.clock(modelData)
    }
  }

  Label {
    id: nowLabel
    theme: root.theme
    size: root.body * 0.85
    color: root.service.past ? root.theme.faint : root.theme.dim
    anchors.right: parent.right
    y: root.trackH + root.body * 0.35
    text: root.replay ? "" : "now"
  }

  Rectangle {
    x: Math.min(root.width - width, root.px(root.at) - width / 2)
    y: -root.body * 0.3
    width: Math.max(2, root.body * (root.service.past ? 0.22 : 0.14))
    height: root.trackH + root.body * 0.6
    radius: width / 2
    color: root.theme.fg
  }

  Label {
    visible: mouse.containsMouse && !mouse.pressed
    theme: root.theme
    size: root.body * 0.9
    x: Arrangement.clamp(mouse.mouseX - implicitWidth / 2, 0, root.width - implicitWidth)
    y: -implicitHeight
    text: Format.clock(root.from + mouse.mouseX / root.width * (root.to - root.from), true)
  }

  MouseArea {
    id: mouse
    anchors.fill: parent
    anchors.topMargin: -root.body * 0.5
    hoverEnabled: true
    cursorShape: Qt.PointingHandCursor
    onPressed: event => root.go(event.x)
    onPositionChanged: event => {
      if (pressed) root.go(event.x)
    }
    onWheel: event => root.service.seek(root.at + (event.angleDelta.y > 0 ? -1 : 1) * (root.to - root.from) / 360)
  }
}
