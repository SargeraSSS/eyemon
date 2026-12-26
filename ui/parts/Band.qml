import QtQuick
import "arrangement.js" as Arrangement
import "format.js" as Format

Item {
  id: root

  required property var theme
  property var shown: null
  property var incidents: []
  property real now: 0
  property real body: 13
  property real gap: body * 1.8

  signal target(string name)
  signal incident(var item)

  readonly property var order: ({ critical: 0, down: 1, alert: 2, calm: 3 })
  readonly property var sections: {
    const s = shown
    if (!s) return []
    const list = v => Array.isArray(v) ? v : []
    const worst = v => list(v).slice().sort((a, b) => order[a.level] - order[b.level])
    const out = []
    const servers = worst(s.targets).map(t => ({
      name: t.name,
      note: t.reason || [typeof t.latency_ms === "number" ? Format.number(t.latency_ms) + " ms" : "", Format.uptime(t.uptime_pct)].filter(Boolean).join("   "),
      level: t.level,
      server: t.name
    }))
    const services = worst(s.services).map(v => ({ name: v.name, note: v.reason || "running", level: v.level }))
    const storage = list(s.disks).map(d => ({ name: d.mount, note: Format.bytes(d.total - d.used) + " free", part: d.pct / 100 }))
    if (s.battery) storage.push({ name: s.battery.charging ? "Battery, charging" : "Battery", note: Format.number(s.battery.pct) + "%", part: s.battery.pct / 100 })
    if (s.disk_io) storage.push({ name: "Read", note: Format.rate(s.disk_io.read) }, { name: "Write", note: Format.rate(s.disk_io.write) })
    const events = list(s.events).slice().sort((a, b) => b.at - a.at).map(e => ({
      name: e.text,
      lead: Format.clock(e.at),
      level: ({ warn: "alert", error: "critical" })[e.severity] || "calm"
    }))
    const past = incidents.filter(i => i && i.at <= now).map(i => ({
      name: i.headline,
      lead: Format.when(i.at, now),
      note: i.until ? Format.span(i.until - i.at) : "now",
      level: i.level,
      item: i
    }))
    if (events.length) out.push({ title: "Events", rows: events, wide: 1.35 })
    if (services.length) out.push({ title: "Services", rows: services, wide: 1 })
    if (servers.length) out.push({ title: "Servers", rows: servers, wide: 1 })
    if (storage.length) out.push({ title: "Storage and power", rows: storage, wide: 1 })
    if (past.length) out.push({ title: "Incidents", rows: past, wide: 1.35 })
    return out
  }
  readonly property var columns: {
    const room = width / (body * 15.5)
    let used = 0, x = 0
    const fits = sections.map(s => {
      const part = Arrangement.clamp((room - used) / s.wide, 0, 1)
      used += s.wide
      return part * s.wide
    })
    const total = fits.reduce((a, b) => a + b, 0) || 1
    return sections.map((s, i) => {
      const w = width * fits[i] / total
      const at = { x: x, w: Math.max(0, w - gap), o: Arrangement.ramp(0.55, 0.95, fits[i] / s.wide) }
      x += w
      return at
    })
  }

  Repeater {
    model: root.sections.length

    Item {
      id: column
      required property int index
      readonly property var section: root.sections[index] || ({ title: "", rows: [] })
      readonly property var at: root.columns[index] || ({ x: 0, w: 0, o: 0 })
      x: at.x
      width: at.w
      height: root.height
      opacity: at.o
      visible: opacity > 0

      Label {
        theme: root.theme
        size: root.body * 0.92
        color: root.theme.faint
        text: column.section.title
      }

      Repeater {
        model: column.section.rows.slice(0, 12)

        Item {
          id: entry
          required property var modelData
          required property int index
          y: root.body * (2 + 1.75 * index)
          width: column.width
          height: root.body * 1.75
          opacity: Arrangement.ramp(-root.body * 0.4, root.body * 0.2, root.height - y - height)
          visible: opacity > 0
          readonly property string level: modelData.level || "calm"
          readonly property bool link: modelData.server !== undefined || modelData.item !== undefined

          Rectangle {
            id: dot
            visible: entry.level !== "calm"
            anchors.verticalCenter: parent.verticalCenter
            width: root.body * 0.45
            height: width
            rotation: 45
            radius: entry.level === "critical" ? 0 : width / 2
            color: entry.level === "down" ? "transparent" : root.theme.level(entry.level, root.theme.fg)
            border.width: 1
            border.color: root.theme.level(entry.level, root.theme.fg)
          }

          Label {
            id: lead
            theme: root.theme
            size: root.body * 0.95
            color: root.theme.faint
            anchors.verticalCenter: parent.verticalCenter
            x: dot.visible ? root.body * 0.9 : 0
            text: entry.modelData.lead || ""
          }

          Label {
            id: title
            theme: root.theme
            size: root.body
            color: entry.level !== "calm" || link.containsMouse ? root.theme.fg : root.theme.mix(root.theme.dim, root.theme.fg, 0.45)
            anchors.verticalCenter: parent.verticalCenter
            x: lead.x + (lead.text ? lead.implicitWidth + root.body * 0.7 : 0)
            width: parent.width - x - (note.text ? note.width + root.body * 0.7 : 0)
            text: entry.modelData.name || ""
          }

          Label {
            id: note
            theme: root.theme
            size: root.body * 0.95
            color: root.theme.dim
            anchors { right: parent.right; verticalCenter: parent.verticalCenter }
            width: Math.min(implicitWidth, Math.max(parent.width * 0.62, parent.width - title.x - title.implicitWidth - root.body * 0.7))
            text: entry.modelData.note || ""
          }

          Rectangle {
            visible: entry.modelData.part !== undefined
            anchors.bottom: parent.bottom
            width: parent.width
            height: 2
            radius: 1
            color: root.theme.alpha(root.theme.fg, 0.08)

            Rectangle {
              width: parent.width * Math.max(0, Math.min(1, entry.modelData.part || 0))
              height: parent.height
              radius: 1
              color: root.theme.dim
            }
          }

          MouseArea {
            id: link
            anchors.fill: parent
            enabled: entry.link
            hoverEnabled: true
            cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
            onClicked: entry.modelData.server !== undefined ? root.target(entry.modelData.server) : root.incident(entry.modelData.item)
          }
        }
      }
    }
  }
}
