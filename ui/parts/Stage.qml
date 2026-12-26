import QtQuick
import "arrangement.js" as Arrangement
import "format.js" as Format

FocusScope {
  id: root

  required property var theme
  required property var service
  required property var settings
  property int fps: settings.fps
  property bool running: true
  property var extraCommands: []

  readonly property var shown: service.state
  readonly property string level: shown ? shown.level : "calm"
  readonly property bool trouble: level !== "calm"
  property string mode: "calm"
  property bool raised: false
  property string subject: "cpu"
  property string pointed: ""
  readonly property bool zoomed: mode === "investigation" && shown !== null
  readonly property bool opened: shown !== null && (mode !== "calm" || raised)
  readonly property bool onServer: subject.startsWith("server:")

  readonly property var spans: [
    { text: "10 min", ms: 600000 },
    { text: "1 hour", ms: 3600000 },
    { text: "1 day", ms: 86400000 },
    { text: "30 days", ms: 2592000000 }
  ]
  property int span: 0
  property var long: null
  readonly property real to: service.past ? service.cursor : service.now
  readonly property real recent: service.replay ? to - spans[0].ms : Math.min(to - 60000, Math.max(to - spans[0].ms, service.oldest))
  readonly property real from: span === 0 ? recent : to - spans[span].ms

  property real openness: opened ? 1 : 0
  property real zoom: zoomed ? 1 : 0
  property real presence: shown ? 1 : 0
  property real leanCpu: leaning("cpu")
  property real leanGpu: leaning("gpu")
  property real leanMem: leaning("mem")
  property real leanNet: leaning("net")
  property real pickCpu: subject === "cpu" ? 1 : 0
  property real pickGpu: subject === "gpu" ? 1 : 0
  property real pickMem: subject === "mem" ? 1 : 0
  property real pickNet: subject === "net" ? 1 : 0
  readonly property var at: Arrangement.arrange(Math.max(1, width), Math.max(1, height), openness, zoom,
    { cpu: leanCpu, gpu: leanGpu, mem: leanMem, net: leanNet },
    { cpu: pickCpu, gpu: pickGpu, mem: pickMem, net: pickNet })

  component Glide: NumberAnimation { duration: 620; easing.type: Easing.InOutCubic }
  Behavior on openness { Glide {} }
  Behavior on zoom { Glide {} }
  Behavior on presence { Glide { duration: 400 } }
  Behavior on leanCpu { Glide {} }
  Behavior on leanGpu { Glide {} }
  Behavior on leanMem { Glide {} }
  Behavior on leanNet { Glide {} }
  Behavior on pickCpu { Glide {} }
  Behavior on pickGpu { Glide {} }
  Behavior on pickMem { Glide {} }
  Behavior on pickNet { Glide {} }

  function leaning(key) {
    return trouble && shown && shown.focus === key ? 1 : 0
  }

  function show(next) {
    raised = false
    mode = next
  }

  function investigate(key) {
    if (zoomed && subject === key) {
      show("overview")
      return
    }
    subject = key
    mode = "investigation"
  }

  function revisit(incident) {
    if (service.now - incident.at < service.hour) service.seek(incident.at + 1000)
    else service.revisit(incident)
    if (mode !== "investigation") mode = "overview"
  }

  function scrub(ms) {
    if (ms > 0 && !service.past) return
    service.seek(service.past ? service.cursor + ms : service.now + ms)
  }

  function back() {
    if (apps.cancel()) return
    if (service.past) service.live()
    else if (mode === "investigation") show("overview")
    else show("calm")
  }

  function stretch(by) {
    span = Math.max(0, Math.min(spans.length - 1, span + by))
  }

  function fetchLong() {
    if (!zoomed || span < 2 && !onServer) return
    const keys = { cpu: ["cpu_total", "cpu_temp"], gpu: ["gpu_util", "gpu_temp"], mem: ["ram_used_pct"], net: ["net_rx_mb_s", "net_tx_mb_s"], disk: ["disk_read_mb_s", "disk_write_mb_s"] }[subject] || ["target:" + subject.slice(7)]
    const got = {}, asked = subject
    for (const key of keys) {
      service.history(key, from, to, 360, reply => {
        if (!Array.isArray(reply.points) || subject !== asked) return
        got[key] = { points: reply.points, band: reply.band }
        long = Object.assign({}, got)
      })
    }
  }

  function restart() {
    long = null
    Qt.callLater(fetchLong)
  }

  onSpanChanged: restart()
  onSubjectChanged: restart()
  onZoomedChanged: restart()
  onTroubleChanged: {
    if (trouble) raised = mode === "calm"
    else if (raised) calmer.restart()
  }

  Timer {
    interval: root.onServer ? 5000 : 60000
    repeat: true
    running: root.zoomed && root.running && (root.span > 1 || root.onServer)
    onTriggered: root.fetchLong()
  }

  Timer {
    id: calmer
    interval: 20000
    onTriggered: if (!root.trouble) root.raised = false
  }

  readonly property var commands: {
    const go = (text, key, run, group) => ({ text: text, key: key, run: run, group: group })
    const list = [
      go("Calm", "1", () => show("calm")),
      go("Overview", "2", () => show("overview")),
      go("Investigate CPU", "C", () => { show("investigation"); subject = "cpu" }),
      go("Investigate GPU", "G", () => { show("investigation"); subject = "gpu" }),
      go("Investigate memory", "M", () => { show("investigation"); subject = "mem" }),
      go("Investigate network", "N", () => { show("investigation"); subject = "net" }),
      go("Investigate disk", "D", () => { show("investigation"); subject = "disk" }),
      go("Game reports", "R", () => report.open("games")),
      go("Week summary", "W", () => report.open("week"))
    ]
    if (service.past) list.unshift(go("Back to now", "End", () => service.live()))
    for (const m of [5, 15, 30]) list.push(go("Go back " + m + " minutes", "", () => scrub(-m * 60000)))
    for (const t of shown && shown.targets || []) list.push(go("Server " + t.name, "", () => { show("investigation"); subject = "server:" + t.name }, t.level))
    for (const i of service.incidents.slice(0, 20)) list.push(go(i.headline, "", () => revisit(i), "incident, " + Format.when(i.at, service.now)))
    if (apps.usable) for (const a of shown.apps || []) if (a.closable) {
      list.push(go("Close " + a.name, "", () => apps.press(a.id), "app"))
      list.push(go((a.paused ? "Resume " : "Pause ") + a.name, "", () => apps.run(a.id, a.paused ? "resume" : "pause"), "app"))
    }
    list.push(go(shown && shown.muted ? "Unmute" : "Mute for an hour", "U", toggleMute))
    for (const s of settings.skins) if (s !== settings.skin) list.push(go("Art: " + s, s === "eye" ? "" : "", () => settings.set("skin", s), "setting"))
    list.push(go(settings.statusColors ? "Status colors off" : "Status colors on", "", () => settings.set("statusColors", !settings.statusColors), "setting"))
    list.push(go(settings.sound ? "Sound off" : "Sound on", "", () => settings.set("sound", !settings.sound), "setting"))
    for (const f of [15, 30, 60]) if (f !== settings.fps) list.push(go("Art at " + f + " frames a second", "", () => settings.set("fps", f), "setting"))
    return list.concat(extraCommands)
  }

  function toggleMute() {
    service.ask({ cmd: "mute", minutes: shown && shown.muted ? 0 : 60 })
  }

  focus: true
  Keys.onPressed: event => {
    const ctrl = event.modifiers & Qt.ControlModifier, shift = event.modifiers & Qt.ShiftModifier
    if (report.kind !== "") {
      if (event.key === Qt.Key_Escape || event.key === Qt.Key_Q) report.close()
      event.accepted = true
      return
    }
    if (ctrl) {
      if (event.key !== Qt.Key_K) return
      menu.open()
      event.accepted = true
      return
    }
    const letters = { [Qt.Key_C]: "cpu", [Qt.Key_G]: "gpu", [Qt.Key_M]: "mem", [Qt.Key_N]: "net", [Qt.Key_D]: "disk" }
    if (letters[event.key]) investigate(letters[event.key])
    else if (event.key === Qt.Key_1) show("calm")
    else if (event.key === Qt.Key_2) show("overview")
    else if (event.key === Qt.Key_3) show("investigation")
    else if (event.key === Qt.Key_Tab) show(["calm", "overview", "investigation"][(["calm", "overview", "investigation"].indexOf(mode) + 1) % 3])
    else if (event.key === Qt.Key_Left) scrub(shift ? -60000 : -10000)
    else if (event.key === Qt.Key_Right) scrub(shift ? 60000 : 10000)
    else if (event.key === Qt.Key_Home) service.seek(service.now - service.hour)
    else if (event.key === Qt.Key_End) service.live()
    else if (event.key === Qt.Key_Down) apps.step(1)
    else if (event.key === Qt.Key_Up) apps.step(-1)
    else if (event.key === Qt.Key_X || event.key === Qt.Key_Delete) apps.press(apps.selected)
    else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) apps.toggle(apps.selected)
    else if (event.key === Qt.Key_Minus) stretch(1)
    else if (event.key === Qt.Key_Plus || event.key === Qt.Key_Equal) stretch(-1)
    else if (event.key === Qt.Key_R) report.open("games")
    else if (event.key === Qt.Key_W) report.open("week")
    else if (event.key === Qt.Key_S) settings.nextSkin()
    else if (event.key === Qt.Key_U) toggleMute()
    else if (event.key === Qt.Key_Slash || event.key === Qt.Key_Question) menu.open()
    else if (event.key === Qt.Key_Escape) back()
    else return
    event.accepted = true
  }

  Rectangle {
    anchors.fill: parent
    color: root.theme.bg
  }

  component Placed: Item {
    property var rect
    x: rect.x
    y: rect.y
    width: rect.w
    height: rect.h
    opacity: rect.o * root.presence
    visible: opacity > 0.01
  }

  Item {
    x: root.at.header.x
    y: root.at.header.y
    width: root.at.header.w
    height: root.at.header.h

    Label {
      theme: root.theme
      size: root.at.body
      color: root.theme.faint
      anchors.verticalCenter: parent.verticalCenter
      opacity: Arrangement.ramp(0, root.at.body * 2, tabs.x - implicitWidth - root.at.body)
      text: root.service.hello ? String(root.service.hello.host || "") : ""
    }

    Row {
      id: tabs
      anchors.verticalCenter: parent.verticalCenter
      x: Math.max(0, Math.min((parent.width - width) / 2, clock.x - width - root.at.body))
      spacing: root.at.body * 1.4
      visible: root.shown !== null

      Repeater {
        model: [["calm", "Calm"], ["overview", "Overview"], ["investigation", "Investigation"]]

        Label {
          id: tab
          required property var modelData
          readonly property bool current: root.zoomed ? modelData[0] === "investigation" : root.opened ? modelData[0] === "overview" : modelData[0] === "calm"
          theme: root.theme
          size: root.at.body
          color: current || tabMouse.containsMouse ? root.theme.mix(root.theme.dim, root.theme.fg, 0.6) : root.theme.faint
          text: modelData[1]

          MouseArea {
            id: tabMouse
            anchors.fill: parent
            anchors.margins: -root.at.body * 0.4
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: root.show(tab.modelData[0])
          }
        }
      }
    }

    Row {
      id: clock
      anchors { right: parent.right; verticalCenter: parent.verticalCenter }
      spacing: root.at.body

      Label {
        theme: root.theme
        size: root.at.body
        color: menuMouse.containsMouse ? root.theme.fg : root.theme.faint
        anchors.verticalCenter: parent.verticalCenter
        visible: root.width > root.at.body * 50 && !root.service.past
        text: "Ctrl K"

        MouseArea {
          id: menuMouse
          anchors.fill: parent
          anchors.margins: -root.at.body * 0.4
          hoverEnabled: true
          cursorShape: Qt.PointingHandCursor
          onClicked: menu.open()
        }
      }

      Label {
        theme: root.theme
        size: root.at.body
        color: root.theme.dim
        anchors.verticalCenter: parent.verticalCenter
        visible: !root.service.past
        text: Format.clock(root.service.now)
      }

      Pill {
        visible: root.service.past
        theme: root.theme
        body: root.at.body
        strong: true
        text: "Back to now"
        onPressed: root.service.live()
      }
    }
  }

  Art {
    id: art
    theme: root.theme
    service: root.service
    settings: root.settings
    x: root.at.art.x
    y: root.at.art.y
    width: root.at.art.w
    height: root.at.art.h
    opacity: root.at.art.o
    running: root.running && opacity > 0
    maxFps: root.fps
    focusPoint: {
      const key = root.pointed || (root.zoomed ? root.subject : root.trouble && root.shown ? root.shown.focus : "")
      const r = root.zoomed && root.at[key] === undefined ? root.at.subject : root.at[key] || (key === "targets" || key === "services" ? root.at.band : null)
      if (!r) return Qt.point(0, 0)
      const dx = r.x + r.w / 2 - x - width / 2, dy = r.y + r.h / 2 - y - height / 2, d = Math.hypot(dx, dy) || 1
      return Qt.point(dx / d * 0.75, -dy / d * 0.75)
    }

    TapHandler { onTapped: root.show(root.opened ? "calm" : "overview") }
  }

  Headline {
    theme: root.theme
    x: root.at.headline.x
    y: root.at.headline.y
    width: root.at.headline.w
    height: root.at.headline.h
    head: root.at.head
    aside: root.zoom * root.at.wide
    body: root.at.body
    level: root.level
    title: {
      if (root.service.missing) return "eyemon is not running"
      if (!root.shown) return "Connecting"
      if (root.service.past) return Format.clock(root.service.cursor, true)
      return root.shown.insight && root.shown.insight.headline || "All calm"
    }
    detail: {
      if (root.service.missing) return "Start it with  systemctl --user start eyemon"
      if (!root.shown) return ""
      const insight = root.shown.insight || ({})
      if (root.service.past) return Format.span(root.service.now - root.service.cursor) + " ago  ·  " + (insight.headline || "All calm")
      return insight.detail || ""
    }
  }

  Repeater {
    model: [
      { key: "cpu", label: "CPU", metric: "cpu_total", heat: "cpu_temp", most: 100 },
      { key: "gpu", label: "GPU", metric: "gpu_util", heat: "gpu_temp", most: 100 },
      { key: "mem", label: "Memory", metric: "ram_used_pct", most: 100 },
      { key: "net", label: "Network", metric: "net_rx_mb_s", mirror: "net_tx_mb_s", most: 0 }
    ]

    Metric {
      id: block
      required property var modelData
      readonly property var rect: root.at[modelData.key]
      readonly property real picked: root.zoom * (root.subject === modelData.key ? 1 : 0)
      x: rect.x
      y: rect.y
      width: rect.w
      height: rect.h
      opacity: rect.o * root.presence
      visible: opacity > 0.01
      theme: root.theme
      service: root.service
      label: modelData.label
      hue: root.theme.hues[modelData.key]
      reading: Format.reading(root.shown, modelData.key)
      metric: modelData.metric
      mirror: modelData.mirror || ""
      heat: modelData.heat || ""
      cores: modelData.key === "cpu" && root.shown && root.shown.cpu ? root.shown.cpu.cores : null
      most: modelData.most
      least: modelData.key === "net" ? 500000 : 10
      write: modelData.key === "net" ? v => Format.rate(v) : v => Format.number(v) + "%"
      from: picked > 0.5 ? root.from : root.recent
      to: root.to
      big: rect.big
      body: root.at.body
      centred: 1 - root.openness
      detail: picked
      long: root.span > 1 && picked > 0 ? root.long : null
      onChosen: root.investigate(modelData.key)
      HoverHandler { onHoveredChanged: root.pointed = hovered ? block.modelData.key : "" }
    }
  }

  Placed {
    rect: root.at.subject
    opacity: root.zoom * root.presence * (root.subject === "disk" || root.onServer ? 1 : 0)

    Metric {
      id: place
      width: parent.width
      height: root.onServer ? parent.height * (charted ? 0.6 : 0) + numbersH : parent.height
      readonly property bool charted: root.long !== null && root.long[metric] !== undefined && root.long[metric].points.length > 1
      theme: root.theme
      service: root.service
      label: root.onServer ? root.subject.slice(7) : "Disk"
      hue: root.theme.mix(root.theme.dim, root.theme.fg, 0.5)
      reading: Format.reading(root.shown, root.subject)
      metric: root.onServer ? "target:" + root.subject.slice(7) : "disk_read_mb_s"
      mirror: root.onServer ? "" : "disk_write_mb_s"
      write: root.onServer ? v => Format.number(v) + " ms" : v => Format.rate(v)
      least: root.onServer ? 10 : 1000000
      from: root.from
      to: root.to
      big: root.at.subject.big
      body: root.at.body
      detail: root.zoom
      long: root.span > 1 || root.onServer ? root.long : null
      onChosen: root.show("overview")
    }

    Band {
      visible: root.onServer
      y: place.height + root.at.body * 2
      width: parent.width
      height: parent.height - y
      theme: root.theme
      body: root.at.body
      now: root.service.now
      shown: root.onServer && root.shown ? ({
        events: (root.shown.events || []).filter(e => String(e.source + " " + e.text).includes(root.subject.slice(7))),
        targets: root.shown.targets
      }) : null
      incidents: root.service.incidents.filter(i => i && String(i.headline).includes(root.subject.slice(7)))
      onTarget: name => root.subject = "server:" + name
      onIncident: item => root.revisit(item)
    }
  }

  Row {
    id: spanRow
    visible: opacity > 0.01
    opacity: root.zoom * root.presence * (root.onServer ? 0 : 1) * Arrangement.ramp(-1, root.at.body, root.at.subject.w - width - root.at.subject.big * 3.2)
    x: root.at.subject.x + root.at.subject.w - width
    y: root.at.subject.y
    spacing: root.at.body * 0.3

    Repeater {
      model: root.spans

      Pill {
        required property var modelData
        required property int index
        theme: root.theme
        body: root.at.body * 0.95
        current: index === root.span
        ink: current ? root.theme.fg : root.theme.dim
        color: current ? root.theme.alpha(root.theme.fg, 0.12) : "transparent"
        text: modelData.text
        onPressed: root.span = index
      }
    }
  }

  Placed {
    rect: root.at.apps

    Apps {
      id: apps
      anchors.fill: parent
      theme: root.theme
      service: root.service
      apps: root.shown && Array.isArray(root.shown.apps) ? root.shown.apps : []
      body: root.at.body
      usable: root.service.usable
      active: root.activeFocus && root.opened
    }
  }

  Placed {
    rect: root.at.band

    Band {
      anchors.fill: parent
      theme: root.theme
      shown: root.shown
      incidents: root.service.incidents
      now: root.to
      body: root.at.body
      onTarget: name => root.investigate("server:" + name)
      onIncident: item => root.revisit(item)
    }
  }

  Placed {
    rect: root.at.timeline

    Timeline {
      anchors.fill: parent
      theme: root.theme
      service: root.service
      body: root.at.body
    }
  }

  Report {
    id: report
    anchors.fill: parent
    theme: root.theme
    service: root.service
    body: root.at.body * 1.05
    onClosed: root.forceActiveFocus()
  }

  Commands {
    id: menu
    anchors.fill: parent
    theme: root.theme
    commands: shown ? root.commands : []
    body: root.at.body * 1.05
    onClosed: root.forceActiveFocus()
  }

  function openMenu() {
    menu.open()
  }

  function openReport(kind) {
    report.open(kind)
  }
}
