import QtQuick

Item {
  id: root

  required property var theme
  property string title: ""
  property string detail: ""
  property string level: "calm"
  property real head: 18
  property real body: 13
  property real aside: 0

  Row {
    id: top
    x: (root.width - width) / 2 * (1 - root.aside)
    y: Math.max(0, (root.height - height - more.height) / 2)
    spacing: root.head * 0.45

    Rectangle {
      id: mark
      visible: root.level !== "calm"
      anchors.verticalCenter: parent.verticalCenter
      width: root.head * 0.42
      height: width
      radius: root.level === "critical" ? 0 : width / 2
      rotation: 45
      color: root.level === "down" ? "transparent" : root.theme.level(root.level, root.theme.fg)
      border.width: Math.max(1, width * 0.16)
      border.color: root.theme.level(root.level, root.theme.fg)
    }

    Label {
      theme: root.theme
      size: root.head
      font.weight: root.level === "calm" ? Font.Normal : Font.Medium
      font.letterSpacing: -root.head * 0.012
      width: Math.min(implicitWidth, root.width - (mark.visible ? mark.width + top.spacing : 0))
      text: root.title
    }
  }

  Label {
    id: more
    theme: root.theme
    size: root.body * 1.08
    fontSizeMode: Text.HorizontalFit
    minimumPixelSize: Math.floor(root.body * 0.85)
    color: root.theme.dim
    y: top.y + top.height + root.body * 0.2
    x: (root.width - width) / 2 * (1 - root.aside)
    width: Math.min(implicitWidth, root.width)
    text: root.detail
  }
}
