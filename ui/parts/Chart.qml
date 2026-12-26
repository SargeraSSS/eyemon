import QtQuick
import QtQuick.Shapes
import "format.js" as Format

Item {
  id: root

  required property var theme
  property color hue: theme.fg
  property var points: []
  property var band: null
  property int revision: 0
  property real from: 0
  property real to: 1
  property real least: 10
  property real most: 0
  property bool flip: false
  property real detail: 0
  property real indent: detail
  property real body: 13
  property real weight: 1
  property var write: v => Format.number(v)

  readonly property var shown: {
    revision
    return Format.windowed(points, from, to, Math.max(16, Math.min(200, width / 4)))
  }
  readonly property real peak: shown.reduce((top, p) => Math.max(top, p[2]), 0)
  readonly property real limit: most > 0 ? most : Format.ceiling(peak, least)
  readonly property var trace: shown.map(p => [px(p[0]), py(p[1])])
  readonly property var runs: Format.pieces(trace)
  readonly property var tip: trace.length ? trace[trace.length - 1] : null
  readonly property var probe: hover.hovered && shown.length ? Format.nearest(shown, from + (hover.point.position.x - inset) / span * (to - from)) : null

  readonly property real inset: indent * body * 5
  readonly property real span: Math.max(1, width - inset)

  function px(at) {
    return inset + (at - from) / (to - from) * span
  }

  function py(v) {
    const y = Math.max(0, Math.min(1, v / limit)) * height
    return flip ? y : height - y
  }

  Repeater {
    model: root.detail > 0 ? 5 : 0

    Item {
      id: rule
      required property int index
      y: root.height * index / 4
      width: root.width
      opacity: root.detail

      Rectangle {
        width: parent.width
        height: 1
        color: root.theme.alpha(root.theme.fg, 0.07)
      }

      Label {
        theme: root.theme
        size: root.body * 0.85
        color: root.theme.faint
        visible: rule.index < 4 && (rule.index === 0 || root.height > root.body * (rule.index === 2 ? 3 : 6))
        y: root.body * 0.2
        text: root.write(root.limit * (4 - rule.index) / 4)
      }
    }
  }

  Rectangle {
    visible: root.band !== null && root.band !== undefined
    readonly property real a: visible ? root.py(root.band[1]) : 0
    readonly property real b: visible ? root.py(root.band[0]) : 0
    x: root.inset
    y: Math.min(a, b)
    width: root.span
    height: Math.max(1, Math.abs(b - a))
    gradient: Gradient {
      GradientStop { position: 0; color: root.theme.alpha(root.theme.fg, 0.1) }
      GradientStop { position: 1; color: root.theme.alpha(root.theme.fg, 0) }
    }

    Label {
      theme: root.theme
      size: root.body * 0.85
      color: root.theme.dim
      opacity: root.detail
      visible: parent.height > implicitHeight * 1.4
      x: root.body * 0.5
      y: root.body * 0.25
      text: "usual"
    }
  }

  Shape {
    anchors.fill: parent
    visible: root.trace.length > 1 && root.height > 2
    preferredRendererType: Shape.CurveRenderer

    ShapePath {
      strokeWidth: -1
      fillGradient: LinearGradient {
        x1: 0
        x2: 0
        y1: root.flip ? root.height : 0
        y2: root.flip ? 0 : root.height
        GradientStop { position: 0; color: root.theme.alpha(root.hue, 0.5) }
        GradientStop { position: 0.6; color: root.theme.alpha(root.hue, 0.16) }
        GradientStop { position: 1; color: root.theme.alpha(root.hue, 0.01) }
      }
      PathSvg { path: root.visible ? root.runs.map(run => Format.curve(run, true, root.flip ? 0 : root.height)).join("") : "" }
    }

    ShapePath {
      strokeWidth: Math.max(1.3, root.body * 0.13) * root.weight
      strokeColor: root.hue
      fillColor: "transparent"
      capStyle: ShapePath.RoundCap
      joinStyle: ShapePath.RoundJoin
      PathSvg { path: root.visible ? root.runs.map(run => Format.curve(run, false, 0)).join("") : "" }
    }
  }

  Rectangle {
    x: -3
    width: root.width * 0.3
    height: root.height + 2
    y: -1
    opacity: 1 - root.indent
    gradient: Gradient {
      orientation: Gradient.Horizontal
      GradientStop { position: 0; color: root.theme.bg }
      GradientStop { position: 1; color: root.theme.alpha(root.theme.bg, 0) }
    }
  }

  Rectangle {
    visible: root.tip !== null && root.height > root.body
    width: root.body * 1.5
    height: width
    radius: width / 2
    x: visible ? root.tip[0] - width / 2 : 0
    y: visible ? root.tip[1] - height / 2 : 0
    color: root.theme.alpha(root.hue, 0.18)

    Rectangle {
      anchors.centerIn: parent
      width: root.body * 0.5
      height: width
      radius: width / 2
      color: root.theme.mix(root.hue, root.theme.fg, 0.35)
    }
  }

  HoverHandler {
    id: hover
    enabled: root.detail > 0.5
  }

  Rectangle {
    visible: root.probe !== null
    x: visible ? root.px(root.probe[0]) : 0
    width: 1
    height: root.height
    color: root.theme.alpha(root.theme.fg, 0.4)

    Label {
      theme: root.theme
      size: root.body
      x: parent.x > root.width / 2 ? -implicitWidth - root.body * 0.6 : root.body * 0.6
      y: root.flip ? root.height - implicitHeight : 0
      text: root.probe ? root.write(root.probe[1]) + "  " + Format.when(root.probe[0], root.to) : ""
    }
  }
}
