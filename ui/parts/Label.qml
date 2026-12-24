import QtQuick

Text {
  required property var theme
  property real size: 13
  property bool even: true

  textFormat: Text.PlainText
  color: theme.fg
  font.family: theme.sans
  font.pixelSize: Math.max(1, size)
  font.features: { "tnum": even ? 1 : 0 }
  elide: Text.ElideRight
  maximumLineCount: 1
}
