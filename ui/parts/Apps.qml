import QtQuick
import Quickshell
import "arrangement.js" as Arrangement
import "format.js" as Format

Item {
  id: root

  required property var theme
  required property var service
  property var apps: []
  property real body: 13
  property bool usable: true
  property bool active: false
  property string opened: ""
  property var stages: ({})
  readonly property real rowH: body * 2.55
  readonly property var byId: {
    const map = {}
    for (const app of apps) if (app && app.id) map[app.id] = app
    return map
  }
  readonly property var people: apps.filter(a => a && a.id && a.kind !== "system").map(a => a.id)
  readonly property var system: apps.find(a => a && a.kind === "system") || null
  readonly property real busiest: apps.reduce((top, a) => Math.max(top, a && a.cpu_pct || 0), 10)
  readonly property real wanted: people.length * rowH + (system ? body * 2 : 0) + (opened ? body * 2.6 : 0)
  readonly property string selected: active && list.currentIndex >= 0 && list.currentIndex < people.length ? people[list.currentIndex] : ""

  function stage(id, value) {
    const next = Object.assign({}, stages)
    if (value) next[id] = Object.assign({ since: Date.now() }, value)
    else delete next[id]
    stages = next
  }

  function press(id) {
    const app = byId[id]
    if (!app || !app.closable || !usable) return
    const now = stages[id]
    if (!now || now.name === "failed") {
      stage(id, { name: "ask" })
      return
    }
    if (Date.now() - now.since < 300) return
    if (now.name === "ask") run(id, "close")
    else if (now.name === "stuck") run(id, "kill")
  }

  function run(id, cmd) {
    const ending = cmd === "close" || cmd === "kill"
    if (ending) stage(id, { name: "closing" })
    service.ask({ cmd: cmd, app: id }, reply => {
      if (!reply.ok) stage(id, { name: "failed", error: String(reply.error || "eyemon refused") })
      else if (cmd === "nice") stage(id, { name: "done", error: "Priority lowered" })
    })
  }

  function step(by) {
    list.currentIndex = Math.max(0, Math.min(people.length - 1, list.currentIndex + by))
  }

  function toggle(id) {
    opened = opened === id ? "" : id
  }

  function cancel() {
    const asked = Object.keys(stages).filter(id => stages[id].name !== "closing")
    if (!asked.length && !opened) return false
    asked.forEach(id => stage(id, null))
    opened = ""
    return true
  }

  onUsableChanged: if (!usable) {
    stages = {}
    opened = ""
  }

  Timer {
    interval: 500
    repeat: true
    running: Object.keys(root.stages).length > 0
    onTriggered: {
      for (const id in root.stages) {
        const s = root.stages[id], age = Date.now() - s.since
        if (!root.byId[id]) root.stage(id, null)
        else if (s.name === "ask" && age > 4000) root.stage(id, null)
        else if (s.name === "closing" && age > 6000) root.stage(id, { name: "stuck" })
        else if ((s.name === "failed" || s.name === "done") && age > 5000) root.stage(id, null)
        else if (s.name === "stuck" && age > 12000) root.stage(id, null)
      }
    }
  }

  ListView {
    id: list
    readonly property real bleed: root.body * 0.6
    property bool scrolled: false
    onMovementEnded: scrolled = !atYBeginning
    onOriginYChanged: if (!scrolled && currentIndex < 0) Qt.callLater(positionViewAtBeginning)
    onCountChanged: if (!scrolled && currentIndex < 0) Qt.callLater(positionViewAtBeginning)
    x: -bleed
    width: parent.width + bleed * 2
    height: Math.max(0, Math.min(contentHeight, parent.height - footer.height))
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    currentIndex: -1
    model: ScriptModel { values: root.people }
    highlightFollowsCurrentItem: false
    move: Transition { NumberAnimation { property: "y"; duration: 260; easing.type: Easing.OutCubic } }
    displaced: Transition { NumberAnimation { property: "y"; duration: 260; easing.type: Easing.OutCubic } }
    remove: Transition { NumberAnimation { property: "opacity"; to: 0; duration: 160 } }
    onCurrentIndexChanged: if (currentIndex >= 0) positionViewAtIndex(currentIndex, ListView.Contain)

    delegate: Item {
      id: row
      required property string modelData
      required property int index
      readonly property var app: root.byId[modelData] || last
      property var last: ({})
      readonly property var doing: root.stages[modelData] || null
      readonly property bool open: root.opened === modelData
      readonly property bool hot: hover.hovered || root.selected === modelData
      onAppChanged: if (root.byId[modelData]) last = app

      width: list.width
      height: root.rowH + (open ? root.body * 2.6 : 0)
      opacity: Arrangement.ramp(0.7, 1, (list.height - (y - list.contentY)) / root.rowH)
      Behavior on height { NumberAnimation { duration: 160; easing.type: Easing.OutCubic } }

      HoverHandler { id: hover }

      Rectangle {
        anchors.fill: parent
        radius: root.body * 0.6
        color: root.theme.alpha(root.theme.fg, row.hot || row.open ? 0.055 : 0)
      }

      MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.LeftButton | Qt.RightButton
        enabled: root.usable && row.app.closable === true
        cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
        onClicked: {
          list.currentIndex = row.index
          root.toggle(row.modelData)
        }
      }

      Item {
        id: line
        x: list.bleed
        width: root.width
        height: root.rowH
        opacity: row.app.paused ? 0.5 : 1

        Item {
          id: icon
          anchors.verticalCenter: parent.verticalCenter
          width: root.body * 1.55
          height: width
          readonly property string source: {
            const name = String(row.app.icon || "")
            if (name.startsWith("/")) return "file://" + name
            return name ? Quickshell.iconPath(name, true) : ""
          }

          Image {
            id: picture
            anchors.fill: parent
            source: icon.source
            sourceSize: Qt.size(64, 64)
            smooth: true
            mipmap: true
            asynchronous: true
          }

          Rectangle {
            anchors.fill: parent
            visible: picture.status !== Image.Ready
            radius: width * 0.28
            color: root.theme.alpha(root.theme.fg, 0.1)

            Label {
              theme: root.theme
              size: parent.width * 0.55
              color: root.theme.dim
              anchors.centerIn: parent
              text: String(row.app.name || "?").charAt(0).toUpperCase()
            }
          }
        }

        Label {
          theme: root.theme
          size: root.body * 1.05
          anchors.verticalCenter: parent.verticalCenter
          x: icon.width + root.body * 0.8
          width: (row.doing ? answer.x : load.x) - x - root.body * 0.8
          text: String(row.app.name || row.modelData) + (row.app.paused ? "  ·  paused" : "")
        }

        Item {
          id: load
          visible: !row.doing
          anchors.verticalCenter: parent.verticalCenter
          height: 3
          width: root.width * 0.16 * Arrangement.ramp(root.body * 24, root.body * 32, root.width)
          x: figures.x - width - root.body * 0.8

          Rectangle {
            height: parent.height
            radius: height / 2
            anchors.right: parent.right
            width: parent.width * Math.min(1, (row.app.cpu_pct || 0) / root.busiest)
            color: root.theme.mix(root.theme.dim, root.theme.hues.cpu, 0.7)
            Behavior on width { NumberAnimation { duration: 300; easing.type: Easing.OutCubic } }
          }
        }

        Row {
          id: figures
          visible: !row.doing
          anchors.verticalCenter: parent.verticalCenter
          x: parent.width - width - cross.width
          spacing: root.body * 0.6

          Label {
            theme: root.theme
            size: root.body
            width: root.body * 2.7
            horizontalAlignment: Text.AlignRight
            text: Format.number(row.app.cpu_pct, row.app.cpu_pct < 9.95 ? 1 : 0) + "%"
          }

          Label {
            theme: root.theme
            size: root.body
            color: root.theme.dim
            width: root.body * 4
            horizontalAlignment: Text.AlignRight
            text: Format.bytes(row.app.mem_bytes)
          }
        }

        Item {
          id: cross
          visible: !row.doing
          anchors { right: parent.right; verticalCenter: parent.verticalCenter }
          width: root.usable ? root.body * 2 : 0
          height: parent.height
          readonly property color ink: crossMouse.containsMouse ? root.theme.fg : root.theme.mix(root.theme.faint, root.theme.fg, row.hot ? 0.5 : 0)

          Repeater {
            model: root.usable && row.app.closable ? [45, -45] : []

            Rectangle {
              required property int modelData
              anchors.right: parent.right
              anchors.rightMargin: root.body * 0.05
              anchors.verticalCenter: parent.verticalCenter
              width: root.body * 0.85
              height: Math.max(1.2, root.body * 0.1)
              rotation: modelData
              antialiasing: true
              color: cross.ink
            }
          }

          MouseArea {
            id: crossMouse
            anchors.fill: parent
            enabled: root.usable && row.app.closable === true
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: root.press(row.modelData)
          }
        }

        Item {
          id: answer
          visible: row.doing !== null
          anchors { right: parent.right; verticalCenter: parent.verticalCenter }
          readonly property string name: row.doing ? row.doing.name : ""
          readonly property bool button: name === "ask" || name === "stuck"
          width: button ? ask.implicitWidth : Math.min(note.implicitWidth, line.width * 0.5)
          height: parent.height

          Pill {
            id: ask
            visible: answer.button
            anchors.verticalCenter: parent.verticalCenter
            theme: root.theme
            body: root.body
            strong: true
            ink: root.theme.level("critical", root.theme.fg)
            text: answer.name === "stuck" ? "Still open. Force?" : "Close?"
            onPressed: root.press(row.modelData)
          }

          Label {
            id: note
            visible: !answer.button
            theme: root.theme
            size: root.body
            color: root.theme.dim
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width
            text: answer.name === "closing" ? "Closing…" : row.doing ? String(row.doing.error || "") : ""
          }
        }
      }

      Row {
        y: root.rowH
        x: list.bleed + icon.width + root.body * 0.8
        visible: row.open
        spacing: root.body * 0.5

        Pill {
          theme: root.theme
          body: root.body * 0.95
          text: row.app.paused ? "Resume" : "Pause"
          onPressed: {
            root.run(row.modelData, row.app.paused ? "resume" : "pause")
            root.opened = ""
          }
        }

        Pill {
          theme: root.theme
          body: root.body * 0.95
          text: "Lower priority"
          onPressed: {
            root.run(row.modelData, "nice")
            root.opened = ""
          }
        }
      }
    }
  }

  Item {
    id: footer
    y: list.height
    width: parent.width
    height: root.system ? root.body * 2 : 0
    visible: root.system !== null && parent.height > root.rowH

    Label {
      theme: root.theme
      size: root.body * 0.95
      color: root.theme.faint
      anchors.verticalCenter: parent.verticalCenter
      x: root.body * 2.35
      text: "System"
    }

    Label {
      theme: root.theme
      size: root.body * 0.95
      color: root.theme.faint
      anchors.verticalCenter: parent.verticalCenter
      anchors.right: parent.right
      anchors.rightMargin: root.usable ? root.body * 2 : 0
      text: root.system ? Format.number(root.system.cpu_pct, 1) + "%   " + Format.bytes(root.system.mem_bytes) : ""
    }
  }
}
