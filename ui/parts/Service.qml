import QtQuick
import Quickshell
import Quickshell.Io

Scope {
  id: root

  property string path: Quickshell.env("EYEMON_SOCKET") || Quickshell.env("XDG_RUNTIME_DIR") + "/eyemon.sock"
  property bool active: true
  property bool withHistory: false

  readonly property int hour: 3600000
  readonly property var metrics: ["cpu_total", "cpu_temp", "gpu_util", "gpu_temp", "ram_used_pct", "net_rx_mb_s", "net_tx_mb_s", "disk_read_mb_s", "disk_write_mb_s"]
  property bool connected: false
  property bool waited: false
  property var hello: null
  property var state: null
  property var replay: null
  property var incidents: []
  property var series: ({})
  property var replayed: ({})
  property var frames: []
  property int revision: 0
  property real cursor: 0
  property real lastLive: 0
  property real lastSeen: 0
  readonly property bool past: cursor > 0
  readonly property bool missing: !connected && waited
  readonly property bool usable: connected && state !== null && !past && state.live !== false
  readonly property real now: { revision; return lastLive > 0 ? lastLive + Math.max(0, Date.now() - lastSeen) : Date.now() }
  readonly property real oldest: {
    revision
    const points = series.cpu_total ? series.cpu_total.points : []
    return points.length ? points[0][0] : now
  }
  readonly property real at: past ? cursor : lastLive
  readonly property var distroIds: hello && hello.distro ? [hello.distro.id].concat(hello.distro.like || []) : []

  property int serial: 0
  property var waiting: ({})

  function ask(question, answered) {
    if (!connected) {
      if (answered) answered({ ok: false, error: "eyemon is not running" })
      return
    }
    const req = ++serial
    if (answered) waiting[req] = answered
    socket.write(JSON.stringify(Object.assign({ req: req }, question)) + "\n")
    socket.flush()
  }

  function seriesOf(metric) {
    revision
    return (replay ? replayed : series)[metric] || null
  }

  function history(metric, from, to, points, answered) {
    ask({ cmd: "history", metric: metric, from: Math.round(from), to: Math.round(to), points: points }, answered)
  }

  function loadHistory() {
    if (!withHistory) return
    const to = now
    for (const metric of metrics) {
      history(metric, to - hour * 1.2, to, 864, reply => {
        if (!Array.isArray(reply.points)) return
        const last = reply.points.length ? reply.points[reply.points.length - 1][0] : 0
        const fresh = (series[metric] ? series[metric].points : []).filter(p => p[0] > last)
        series[metric] = { points: reply.points.concat(fresh), band: reply.band }
        revision++
      })
    }
    history("cpu_cores", to - hour, to, 720, reply => {
      const cores = (Array.isArray(reply.points) ? reply.points : []).filter(p => Array.isArray(p[1]))
      if (!cores.length) return
      frames = cores.concat(frames.filter(f => f[0] > cores[cores.length - 1][0]))
      revision++
    })
    askIncidents()
  }

  function askIncidents() {
    ask({ cmd: "incidents" }, reply => {
      if (Array.isArray(reply.items)) incidents = reply.items.slice(0, 200)
    })
  }

  function seek(at) {
    if (!connected) return
    if (replay) {
      cursor = Math.max(replay.from, Math.min(replay.to, at || replay.to))
      state = replay.states.reduce((best, s) => Math.abs(s.at - cursor) < Math.abs(best.at - cursor) ? s : best)
      return
    }
    if (!at || at > now - 2000) {
      live()
      return
    }
    cursor = Math.max(now - hour, oldest, at)
    pace.running = true
  }

  function live() {
    if (!past) return
    replay = null
    cursor = 0
    pace.stop()
    ask({ cmd: "seek", at: null })
    loadHistory()
  }

  function revisit(incident) {
    ask({ cmd: "incident", id: incident.id }, reply => {
      const states = (Array.isArray(reply.states) ? reply.states : []).filter(s => s && s.at > 0)
      if (!states.length) return
      const from = states[0].at, to = states[states.length - 1].at
      replayed = {}
      for (const metric of metrics) {
        history(metric, from - 600000, Math.max(to, from + 1000), 400, answer => {
          if (Array.isArray(answer.points)) replayed[metric] = { points: answer.points, band: answer.band }
          revision++
        })
      }
      replay = { item: reply.item, states: states, from: from, to: Math.max(to, from + 1000) }
      seek(Math.max(from, Math.min(to, reply.item.at + 1000)))
    })
  }

  function take(message) {
    if (!message || typeof message !== "object") return
    if (message.type === "hello") hello = message
    else if (message.type === "state") takeState(message)
    if (message.req !== undefined && waiting[message.req]) {
      const answered = waiting[message.req]
      delete waiting[message.req]
      answered(message)
    }
  }

  function takeState(s) {
    s.level = String(s.level || "calm")
    s.apps = Array.isArray(s.apps) ? s.apps.filter(a => a && a.id) : []
    if (s.live === false) {
      if (past && !replay) state = s
      return
    }
    const first = lastLive === 0
    const before = state
    lastLive = s.at || Date.now()
    lastSeen = Date.now()
    if (past) {
      revision++
      return
    }
    state = s
    if (!withHistory) return
    if (first) loadHistory()
    else if (before && before.level !== s.level) askIncidents()
    const values = {
      cpu_total: s.cpu && s.cpu.pct,
      cpu_temp: s.cpu && s.cpu.temp,
      gpu_util: s.gpu && s.gpu.pct,
      gpu_temp: s.gpu && s.gpu.temp,
      ram_used_pct: s.mem && s.mem.pct,
      net_rx_mb_s: s.net && s.net.rx,
      net_tx_mb_s: s.net && s.net.tx,
      disk_read_mb_s: s.disk_io && s.disk_io.read,
      disk_write_mb_s: s.disk_io && s.disk_io.write
    }
    const oldest = s.at - hour * 1.2
    for (const metric of metrics) {
      const v = values[metric]
      if (typeof v !== "number" || !isFinite(v)) continue
      if (!series[metric]) series[metric] = { points: [], band: null }
      const points = series[metric].points
      points.push([s.at, v, v])
      while (points[0][0] < oldest) points.shift()
    }
    if (s.cpu && Array.isArray(s.cpu.cores)) {
      frames.push([s.at, s.cpu.cores])
      while (frames.length > 3600) frames.shift()
    }
    revision++
  }

  onActiveChanged: if (!active) socket.connected = false

  Socket {
    id: socket
    path: root.path
    connected: false
    onConnectionStateChanged: {
      root.connected = connected
      root.waited = true
      if (connected) return
      const lost = root.waiting
      root.waiting = {}
      for (const req in lost) lost[req]({ ok: false, error: "the connection was lost" })
      root.state = null
      root.replay = null
      root.cursor = 0
      root.lastLive = 0
      root.series = {}
      root.frames = []
      root.revision++
    }
    parser: SplitParser {
      onRead: line => {
        let message = null
        try {
          message = JSON.parse(line)
        } catch (e) {
          return
        }
        root.take(message)
      }
    }
  }

  Process {
    id: probe
    command: ["test", "-S", root.path]
    onExited: code => {
      if (code === 0) socket.connected = true
      else root.waited = true
    }
  }

  Timer {
    interval: 2000
    repeat: true
    triggeredOnStart: true
    running: root.active && !root.connected
    onTriggered: {
      socket.connected = false
      probe.running = true
    }
  }

  Timer {
    id: pace
    interval: 90
    onTriggered: if (root.past && !root.replay) root.ask({ cmd: "seek", at: Math.round(root.cursor) })
  }

  Timer {
    interval: 1000
    repeat: true
    running: root.past
    onTriggered: root.revision++
  }
}
