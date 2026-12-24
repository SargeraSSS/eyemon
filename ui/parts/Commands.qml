import QtQuick

Item {
  id: root

  required property var theme
  property var commands: []
  property real body: 14
  property bool shown: false
  property int index: 0
  readonly property var found: {
    const words = input.text.toLowerCase().split(/\s+/).filter(Boolean)
    return commands.filter(c => words.every(w => (c.text + " " + (c.group || "")).toLowerCase().includes(w)))
  }
  readonly property real rowH: body * 2.3

  signal closed()

  function open() {
    input.text = ""
    index = 0
    shown = true
    input.forceActiveFocus()
  }

  function close() {
    shown = false
    input.focus = false
    closed()
  }

  function run(command) {
    close()
    if (command) command.run()
  }

  function move(by) {
    index = Math.max(0, Math.min(found.length - 1, index + by))
    list.positionViewAtIndex(index, ListView.Contain)
  }

  visible: opacity > 0
  opacity: shown ? 1 : 0

  Rectangle {
    anchors.fill: parent
    color: root.theme.alpha(root.theme.bg, 0.9)

    MouseArea {
      anchors.fill: parent
      hoverEnabled: true
      onClicked: root.close()
      onWheel: event => event.accepted = true
    }
  }

  Item {
    id: sheet
    width: Math.min(root.width * 0.9, root.body * 40)
    height: Math.min(root.height * 0.76, root.body * 34)
    anchors.horizontalCenter: parent.horizontalCenter
    y: root.height * 0.12

    TextInput {
      id: input
      width: parent.width
      height: root.body * 3
      verticalAlignment: TextInput.AlignVCenter
      color: root.theme.fg
      font.family: root.theme.sans
      font.pixelSize: root.body * 1.6
      selectionColor: root.theme.alpha(root.theme.fg, 0.3)
      clip: true
      maximumLength: 80
      onTextChanged: root.index = 0
      Keys.onPressed: event => {
        const ctrl = event.modifiers & Qt.ControlModifier
        if (event.key === Qt.Key_Escape || ctrl && event.key === Qt.Key_K) root.close()
        else if (event.key === Qt.Key_Down || ctrl && event.key === Qt.Key_N) root.move(1)
        else if (event.key === Qt.Key_Up || ctrl && event.key === Qt.Key_P) root.move(-1)
        else if (event.key === Qt.Key_PageDown) root.move(8)
        else if (event.key === Qt.Key_PageUp) root.move(-8)
        else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) root.run(root.found[root.index])
        else return
        event.accepted = true
      }

      Label {
        theme: root.theme
        size: root.body * 1.6
        color: root.theme.faint
        anchors.verticalCenter: parent.verticalCenter
        visible: input.text === ""
        text: "What do you want to do?"
      }
    }

    Rectangle {
      y: input.height
      width: parent.width
      height: 1
      color: root.theme.line
    }

    ListView {
      id: list
      y: input.height + root.body * 0.7
      width: parent.width
      height: parent.height - y
      clip: true
      boundsBehavior: Flickable.StopAtBounds
      model: root.found

      delegate: Item {
        id: row
        required property var modelData
        required property int index
        width: list.width
        height: root.rowH

        Rectangle {
          anchors.fill: parent
          radius: root.body * 0.5
          color: root.theme.alpha(root.theme.fg, row.index === root.index ? 0.09 : 0)
        }

        Label {
          theme: root.theme
          size: root.body * 1.05
          color: row.index === root.index ? root.theme.fg : root.theme.mix(root.theme.dim, root.theme.fg, 0.5)
          anchors.verticalCenter: parent.verticalCenter
          x: root.body * 0.8
          width: hint.x - x - root.body
          text: row.modelData.text
        }

        Label {
          id: hint
          theme: root.theme
          size: root.body * 0.95
          color: root.theme.faint
          anchors { right: parent.right; rightMargin: root.body * 0.8; verticalCenter: parent.verticalCenter }
          text: row.modelData.key || row.modelData.group || ""
        }

        MouseArea {
          anchors.fill: parent
          hoverEnabled: true
          cursorShape: Qt.PointingHandCursor
          onPositionChanged: root.index = row.index
          onClicked: root.run(row.modelData)
        }
      }
    }
  }
}
