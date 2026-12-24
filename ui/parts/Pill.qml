import QtQuick

Rectangle {
  id: root

  required property var theme
  property string text: ""
  property real body: 13
  property bool strong: false
  property bool current: false
  property color ink: theme.fg

  signal pressed()

  implicitWidth: label.implicitWidth + body * 1.5
  implicitHeight: body * 1.95
  radius: height / 2
  color: strong ? root.ink : theme.alpha(theme.fg, mouse.pressed ? 0.2 : mouse.containsMouse || current ? 0.13 : 0.06)

  Label {
    id: label
    theme: root.theme
    size: root.body
    color: root.strong ? root.theme.bg : root.ink
    font.weight: root.strong ? Font.Medium : Font.Normal
    anchors.centerIn: parent
    width: Math.min(implicitWidth, root.width - root.body)
    text: root.text
  }

  MouseArea {
    id: mouse
    anchors.fill: parent
    hoverEnabled: true
    cursorShape: Qt.PointingHandCursor
    onClicked: root.pressed()
  }
}
