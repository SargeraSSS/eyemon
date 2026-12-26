import QtQuick
import Quickshell
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "parts"

BarWidget {
  id: root

  moduleName: "sargerasss.eyemon"
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  readonly property bool acceptsUnderFullscreen: true
  property bool popupOpen: false
  property bool popoutSwitchClosing: false
  readonly property var here: QsWindow.window ? QsWindow.window.screen : null
  readonly property var elsewhere: Quickshell.screens.find(s => s.name === prefs.monitor)
    || Quickshell.screens.find(s => here && s.name !== here.name) || null
  readonly property string level: link.state ? link.state.level : "calm"
  readonly property bool first: !bar || typeof bar.moduleWidgets !== "function" || bar.moduleWidgets(moduleName)[0] === root

  function open() {
    popupOpen = true
  }

  function close() {
    popupOpen = false
  }

  function closeForPopoutSwitch() {
    popoutSwitchClosing = true
    popupOpen = false
    Qt.callLater(() => popoutSwitchClosing = false)
  }

  function togglePanel() {
    popupOpen = !popupOpen
  }

  function expand() {
    popupOpen = false
    Quickshell.execDetached(["sh", "-c",
      'qs -p "$1" ipc call eyemon quit 2>/dev/null || QS_APP_ID=eyemon EYEMON_QUIET=1 EYEMON_BESIDE="$2" exec qs -n -d -p "$1"',
      "sh", String(Qt.resolvedUrl("shell.qml")).replace("file://", ""), here ? here.name : ""])
  }

  Settings { id: prefs }

  Service { id: link }

  Theme {
    id: paint
    statusColors: prefs.statusColors
    backdrop: Commons.Color.popups.background
  }

  Chime {
    service: link
    allowed: prefs.sound && root.first
  }

  ShellIpc {
    target: "sargerasss.eyemon"

    function open(): void { root.open() }
    function close(): void { root.close() }
    function toggle(): void { root.togglePanel() }
    function expand(): void { root.expand() }
  }

  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    hasVisualContent: true
    fixedWidth: root.vertical ? -1 : Style.bar.iconSlot + Style.space(4)
    fixedHeight: root.vertical ? Style.bar.iconSlot : -1
    tooltipText: link.missing ? "eyemon is not running"
      : link.state && link.state.insight ? String(link.state.insight.headline || "").replace(/[<>&]/g, "") : "eyemon"
    onPressed: mouseButton => mouseButton === Qt.LeftButton ? root.togglePanel() : root.expand()

    Art {
      anchors.centerIn: parent
      width: Style.bar.iconSlot
      height: width
      scale: button.pressScale
      theme: ({
        bg: root.bar && root.bar.background ? root.bar.background : Commons.Color.bar.background,
        fg: button.foreground,
        hues: { cpu: button.foreground, gpu: button.foreground, mem: button.foreground, net: button.foreground, eye: button.foreground },
        status: paint.status
      })
      service: link
      settings: ({ skin: "eye" })
      maxFps: 8
      running: root.visible && !root.underFullscreen
      opacity: link.missing ? 0.5 : 1
      enabled: false
    }

    Rectangle {
      visible: root.level !== "calm"
      width: Style.space(root.level === "critical" ? 6 : 5)
      height: width
      radius: root.level === "critical" ? 0 : width / 2
      rotation: 45
      anchors { right: parent.right; top: parent.top; margins: Style.space(3) }
      color: root.level === "down" ? "transparent" : paint.level(root.level, button.foreground)
      border.width: 1
      border.color: paint.level(root.level, button.foreground)
    }
  }

  KeyboardPanel {
    id: panel
    anchorItem: root
    owner: root
    bar: root.bar
    open: root.popupOpen
    focusTarget: loadedContent
    contentWidth: fittedContentWidth(Style.space(380))
    contentHeight: fittedContentHeight(loadedContentHeight, availableCardHeight * 0.86)
    onOpenChanged: if (!open && loadedContent) loadedContent.rest()

    content: Component {
      Card {
        width: parent ? parent.width : 0
        theme: paint
        service: link
        settings: prefs
        body: Style.font.body
        tallest: panel.availableCardHeight * 0.86 - panel.verticalContentInset
        running: root.popupOpen
        secondScreen: root.elsewhere ? root.elsewhere.name : ""
        onClosed: root.close()
        onExpanded: root.expand()
      }
    }
  }
}
