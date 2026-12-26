import QtQuick
import "arrangement.js" as Arrangement
import "format.js" as Format

FocusScope {
  id: root

  required property var theme
  required property var service
  required property var settings
  property real body: 12
  property real tallest: 700
  property bool running: true
  property string secondScreen: ""
  readonly property var shown: service.state
  readonly property real gap: body * 1.1
  readonly property real appsRoom: Math.max(body * 6, tallest - art.height - headline.height - (shown ? numbers.height : 0) - actions.height - gap * 4)

  signal closed()
  signal expanded()

  implicitHeight: art.height + headline.height + actions.height + gap * 2 + (shown ? numbers.height + apps.height + gap * 2 : 0)

  function toggleMute() {
    service.ask({ cmd: "mute", minutes: shown && shown.muted ? 0 : 60 })
  }

  function rest() {
    apps.cancel()
  }

  focus: true
  Keys.onPressed: event => {
    if (event.key === Qt.Key_Down || event.key === Qt.Key_J) apps.step(1)
    else if (event.key === Qt.Key_Up || event.key === Qt.Key_K) apps.step(-1)
    else if (event.key === Qt.Key_X || event.key === Qt.Key_Delete) apps.press(apps.selected)
    else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) apps.toggle(apps.selected)
    else if (event.key === Qt.Key_O) root.expanded()
    else if (event.key === Qt.Key_S) root.settings.nextSkin()
    else if (event.key === Qt.Key_U) root.toggleMute()
    else if (event.key === Qt.Key_Escape || event.key === Qt.Key_Q) {
      if (!apps.cancel()) root.closed()
    } else return
    event.accepted = true
  }

  Art {
    id: art
    theme: root.theme
    service: root.service
    settings: root.settings
    width: parent.width
    height: root.width * 0.46
    running: root.running
    maxFps: root.settings.fps
    focusPoint: {
      const i = root.shown && root.shown.level !== "calm" ? Arrangement.METRICS.indexOf(root.shown.focus) : -1
      return i < 0 ? Qt.point(0, 0) : Qt.point((i - 1.5) * 0.45, -0.5)
    }
  }

  Headline {
    id: headline
    y: art.height + root.gap * 0.4
    width: parent.width
    height: root.body * 3.6
    theme: root.theme
    head: root.body * 1.55
    body: root.body
    level: root.shown ? root.shown.level : "calm"
    title: root.service.missing ? "eyemon is not running" : !root.shown ? "Connecting" : root.shown.insight && root.shown.insight.headline || "All calm"
    detail: root.service.missing ? "Start it with  systemctl --user start eyemon" : root.shown && root.shown.insight ? root.shown.insight.detail || "" : ""
  }

  Row {
    id: numbers
    y: headline.y + headline.height + root.gap * 0.6
    width: parent.width
    height: root.body * 6
    visible: root.shown !== null

    Repeater {
      model: [["cpu", "CPU"], ["gpu", "GPU"], ["mem", "Memory"], ["net", "Network"]]

      Metric {
        required property var modelData
        width: numbers.width / 4
        height: numbers.height
        theme: root.theme
        service: root.service
        label: modelData[1]
        hue: root.theme.hues[modelData[0]]
        reading: Format.reading(root.shown, modelData[0])
        big: Math.min(root.body * 2.3, root.width * 0.075)
        body: root.body * 0.95
        centred: 1
        onChosen: root.expanded()
      }
    }
  }

  Apps {
    id: apps
    y: numbers.y + numbers.height + root.gap
    width: parent.width
    height: Math.min(root.appsRoom, wanted)
    visible: root.shown !== null
    theme: root.theme
    service: root.service
    apps: root.shown && Array.isArray(root.shown.apps) ? root.shown.apps : []
    body: root.body
    usable: root.service.usable
    active: root.activeFocus
  }

  Row {
    id: actions
    anchors.bottom: parent.bottom
    anchors.horizontalCenter: parent.horizontalCenter
    spacing: root.body * 0.5

    Pill {
      theme: root.theme
      body: root.body * 0.95
      text: root.secondScreen ? "Show on " + root.secondScreen : "Fill the screen"
      onPressed: root.expanded()
    }

    Pill {
      theme: root.theme
      body: root.body * 0.95
      text: "Art: " + root.settings.skin
      onPressed: root.settings.nextSkin()
    }

    Pill {
      visible: root.shown !== null
      theme: root.theme
      body: root.body * 0.95
      current: root.shown !== null && root.shown.muted === true
      text: current ? "Muted" : "Mute"
      onPressed: root.toggleMute()
    }
  }
}
