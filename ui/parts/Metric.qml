import QtQuick
import "arrangement.js" as Arrangement
import "format.js" as Format

Item {
  id: root

  required property var theme
  required property var service
  property string label: ""
  property color hue: theme.fg
  property var reading: Format.reading(null, "")
  property string metric: ""
  property string mirror: ""
  property string heat: ""
  property var cores: null
  property real most: 0
  property real least: 10
  property var write: v => Format.number(v)
  property real from: 0
  property real to: 1
  property real big: 30
  property real body: 13
  property real centred: 0
  property real detail: 0
  property var long: null
  property bool lit: false

  signal chosen()

  readonly property real numbersH: name.height + number.height + factsRow.height
  readonly property real room: height - numbersH - body * 0.9
  readonly property real coresH: cores ? room * Arrangement.ramp(body * 7, body * 11, room) * 0.34 : 0
  readonly property real heatH: heat ? room * detail * 0.24 : 0
  readonly property real chartH: room - (coresH > 1 ? coresH + body * (0.9 + 0.9 * detail) : 0) - (heatH > 1 ? heatH + body * 1.4 : 0)

  function points(key) {
    const s = long && long[key] || service.seriesOf(key)
    return s ? s.points : []
  }

  function usual(key) {
    const s = long && long[key] || service.seriesOf(key)
    return s && s.band ? s.band : null
  }

  Row {
    id: name
    x: (root.width - width) / 2 * root.centred
    height: root.body * 1.6
    spacing: root.body * 0.5

    Rectangle {
      anchors.verticalCenter: parent.verticalCenter
      width: root.body * 0.55
      height: width
      radius: width / 2
      color: root.hue
    }

    Label {
      theme: root.theme
      size: root.body
      color: root.lit || mouse.containsMouse ? root.theme.fg : root.theme.dim
      anchors.verticalCenter: parent.verticalCenter
      text: root.label
    }
  }

  Row {
    id: number
    x: (root.width - width) / 2 * root.centred - root.big * 0.05 * (1 - root.centred)
    y: name.height
    height: root.big * 1.16
    spacing: root.big * 0.1

    Label {
      id: digits
      even: false
      theme: root.theme
      size: root.reading.word ? root.big * 0.56 : root.big
      color: root.theme.level(root.reading.level, root.theme.fg)
      font.weight: root.big > 40 ? Font.Light : Font.Normal
      font.letterSpacing: -root.big * 0.035
      elide: Text.ElideNone
      text: root.reading.value
    }

    Label {
      theme: root.theme
      size: Math.max(root.body * 0.9, root.big * 0.42)
      color: root.theme.dim
      anchors.baseline: digits.baseline
      elide: Text.ElideNone
      text: root.reading.unit
    }
  }

  Row {
    id: factsRow
    x: (root.width - Math.min(root.width, reach)) / 2 * root.centred
    y: name.height + number.height
    height: root.body * 1.6
    spacing: root.body * 0.9
    readonly property real reach: {
      let sum = 0
      for (let i = 0; i < factsList.count; i++) {
        const item = factsList.itemAt(i)
        if (item && sum + item.implicitWidth <= root.width) sum += item.implicitWidth + spacing
        else break
      }
      return Math.max(0, sum - spacing)
    }

    Repeater {
      id: factsList
      model: root.reading.facts

      Label {
        id: fact
        required property var modelData
        required property int index
        theme: root.theme
        size: root.body
        color: root.theme.level(modelData.level, root.theme.mix(root.theme.dim, root.theme.fg, index === 0 ? 0.6 : 0))
        font.weight: modelData.level === "calm" ? Font.Normal : Font.DemiBold
        elide: Text.ElideNone
        opacity: Arrangement.ramp(-1, root.body * 0.3, root.width - x - implicitWidth)
        text: modelData.text
      }
    }
  }

  Item {
    id: plots
    y: root.numbersH + root.body * 0.9
    width: root.width
    height: Math.max(0, root.chartH)
    opacity: Arrangement.ramp(root.body * 1.2, root.body * 3.5, root.chartH)
    visible: opacity > 0

    Chart {
      theme: root.theme
      width: parent.width
      height: root.mirror ? parent.height * 0.66 : parent.height
      hue: root.hue
      points: root.points(root.metric)
      band: root.usual(root.metric)
      revision: root.service.revision
      from: root.from
      to: root.to
      most: root.most
      least: root.least
      detail: root.detail
      body: root.body
      write: root.write
    }

    Chart {
      theme: root.theme
      visible: root.mirror !== ""
      y: parent.height * 0.66 + 2
      width: parent.width
      height: parent.height * 0.34 - 2
      flip: true
      hue: root.theme.mix(root.hue, root.theme.dim, 0.35)
      points: visible ? root.points(root.mirror) : []
      revision: root.service.revision
      from: root.from
      to: root.to
      least: root.least * 0.5
      body: root.body
      weight: 0.8
      indent: root.detail
      write: root.write
    }
  }

  Label {
    theme: root.theme
    size: root.body * 0.9
    color: root.theme.dim
    y: grid.y - root.body * 1.3
    visible: grid.visible
    opacity: root.detail
    text: "Cores"
  }

  Cores {
    id: grid
    y: plots.y + plots.height + root.body * (0.9 + 0.9 * root.detail)
    width: root.width
    height: Math.max(0, root.coresH)
    visible: root.coresH > root.body
    opacity: Arrangement.ramp(root.body, root.body * 2.5, root.coresH)
    theme: root.theme
    hue: root.hue
    frames: root.service.frames
    cores: root.cores || []
    inset: root.detail * root.body * 5
    revision: root.service.revision
    from: root.from
    to: root.to
  }

  Item {
    y: root.height - root.heatH
    width: root.width
    height: root.heatH
    visible: root.heatH > root.body * 2
    opacity: root.detail

    Label {
      theme: root.theme
      size: root.body * 0.9
      color: root.theme.dim
      y: -root.body * 1.3
      text: "Temperature"
    }

    Chart {
      theme: root.theme
      anchors.fill: parent
      hue: root.theme.mix(root.hue, root.theme.fg, 0.35)
      points: root.heat ? root.points(root.heat) : []
      band: root.usual(root.heat)
      revision: root.service.revision
      from: root.from
      to: root.to
      most: 110
      detail: root.detail
      body: root.body
      write: v => Format.number(v) + "°"
    }
  }

  MouseArea {
    id: mouse
    width: parent.width
    height: root.detail > 0.5 ? root.numbersH : parent.height
    hoverEnabled: true
    cursorShape: Qt.PointingHandCursor
    onClicked: root.chosen()
  }
}
