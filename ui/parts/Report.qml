import QtQuick
import "arrangement.js" as Arrangement
import "format.js" as Format

Item {
  id: root

  required property var theme
  required property var service
  property string kind: ""
  property real body: 14
  property var sessions: null
  property var week: null
  property string problem: ""
  readonly property real pad: Math.min(width, height) * 0.08

  signal closed()

  function open(which) {
    kind = which
    problem = ""
    service.ask({ cmd: which === "week" ? "week" : "sessions" }, reply => {
      if (reply.ok === false) problem = String(reply.error || "")
      else if (reply.type === "week") week = reply
      else sessions = Array.isArray(reply.items) ? reply.items.slice().sort((a, b) => b.from - a.from) : []
    })
  }

  function close() {
    kind = ""
    closed()
  }

  visible: opacity > 0
  opacity: kind !== "" ? 1 : 0
  Behavior on opacity { NumberAnimation { duration: 180; easing.type: Easing.OutCubic } }

  Rectangle {
    anchors.fill: parent
    color: root.theme.bg

    MouseArea {
      anchors.fill: parent
      hoverEnabled: true
      onWheel: event => event.accepted = true
    }
  }

  Label {
    id: title
    theme: root.theme
    size: root.body * 2.1
    font.letterSpacing: -size * 0.015
    x: root.pad
    y: root.pad
    width: root.width - root.pad * 2 - back.width
    text: root.kind === "week" ? "The last seven days" : "Game reports"
  }

  Pill {
    id: back
    theme: root.theme
    body: root.body
    anchors { right: parent.right; rightMargin: root.pad; verticalCenter: title.verticalCenter }
    text: "Close"
    onPressed: root.close()
  }

  Label {
    theme: root.theme
    size: root.body * 1.1
    color: root.theme.dim
    x: root.pad
    y: title.y + title.height + root.body
    width: root.width - root.pad * 2
    visible: text !== ""
    text: root.problem ? root.problem : root.kind === "games" && root.sessions && !root.sessions.length ? "No games yet. A report appears here after you play one." : ""
  }

  ListView {
    id: games
    visible: root.kind === "games"
    x: root.pad
    y: title.y + title.height + root.body * 2
    width: root.width - root.pad * 2
    height: root.height - y - root.pad * 0.5
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    model: root.sessions || []
    spacing: root.body * 1.6

    delegate: Item {
      id: game
      required property var modelData
      readonly property var numbers: [
        ["CPU peak", Format.number(modelData.cpu_temp_max) + "°C"],
        ["GPU peak", Format.number(modelData.gpu_temp_max) + "°C"],
        ["Video memory", Format.bytes(modelData.vram_max)],
        ["Power", Format.number(modelData.power_avg_w) + " W"],
        ["Slowed by heat", modelData.throttled_s > 0 ? Format.span(modelData.throttled_s * 1000) : "never"]
      ]
      width: games.width
      height: root.body * 6

      Label {
        id: gameName
        theme: root.theme
        size: root.body * 1.35
        width: parent.width - length.width - root.body
        text: game.modelData.app || ""
      }

      Label {
        id: length
        theme: root.theme
        size: root.body
        color: root.theme.dim
        anchors { right: parent.right; baseline: gameName.baseline }
        text: Format.when(game.modelData.from, root.service.now) + "   " + Format.span(game.modelData.to - game.modelData.from)
      }

      Repeater {
        model: game.numbers

        Column {
          id: cell
          required property var modelData
          required property int index
          readonly property real step: Math.max(game.width / game.numbers.length, root.body * 7.5)
          x: index * step
          y: root.body * 2.4
          spacing: root.body * 0.15
          opacity: Arrangement.ramp(step * 0.7, step * 0.95, game.width - x)

          Label { theme: root.theme; size: root.body * 0.9; color: root.theme.faint; text: cell.modelData[0] }
          Label { theme: root.theme; size: root.body * 1.25; text: cell.modelData[1] }
        }
      }
    }
  }

  Grid {
    visible: root.kind === "week" && root.week !== null
    x: root.pad
    y: title.y + title.height + root.body * 2.5
    width: root.width - root.pad * 2
    columns: Math.max(1, Math.min(3, Math.floor(width / (root.body * 15))))
    rowSpacing: root.body * 2.6
    readonly property var w: root.week || ({})

    Repeater {
      model: [
        ["Calm", Format.number(parent.w.calm_pct, 1), "%"],
        ["Incidents", Format.number(parent.w.incidents), ""],
        ["Running", Format.number(parent.w.uptime_pct, 1), "%"],
        ["Hottest CPU", Format.number(parent.w.cpu_temp_max), "°C"],
        ["Fullest memory", Format.number(parent.w.ram_max_pct), "%"],
        ["Busiest app", String(parent.w.busiest_app || "–"), ""]
      ]

      Column {
        id: fact
        required property var modelData
        width: parent.width / parent.columns
        readonly property bool word: modelData[0] === "Busiest app"

        Label { theme: root.theme; size: root.body; color: root.theme.dim; text: fact.modelData[0] }

        Row {
          spacing: root.body * 0.3

          Label {
            id: figure
            theme: root.theme
            size: root.body * (fact.word ? 2.2 : 4.2)
            height: root.body * 5
            verticalAlignment: Text.AlignVCenter
            font.weight: Font.Light
            font.letterSpacing: -size * 0.03
            width: Math.min(implicitWidth, fact.width - root.body)
            text: fact.modelData[1]
          }

          Label {
            theme: root.theme
            size: root.body * 1.6
            color: root.theme.dim
            anchors.baseline: figure.baseline
            text: fact.modelData[2]
          }
        }
      }
    }
  }
}
