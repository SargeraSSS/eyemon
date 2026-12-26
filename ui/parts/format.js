.pragma library

function number(v, digits) {
  return typeof v === "number" && isFinite(v) ? v.toFixed(digits || 0) : "–"
}

function amount(bytes) {
  if (typeof bytes !== "number" || !isFinite(bytes)) return ["–", ""]
  const units = ["B", "kB", "MB", "GB", "TB"]
  let v = Math.max(0, bytes), i = 0
  while (v >= 999.5 && i < units.length - 1) {
    v /= 1000
    i++
  }
  return [v.toFixed(i > 1 && v < 9.95 ? 1 : 0), units[i]]
}

function bytes(v) {
  return amount(v).join(" ").trim()
}

function part(used, total) {
  const a = amount(used), b = amount(total)
  return a[1] === b[1] ? a[0] + " of " + b.join(" ") : a.join(" ") + " of " + b.join(" ")
}

function rate(v) {
  const [n, unit] = amount(v)
  return unit ? n + " " + unit + "/s" : n
}

function uptime(pct) {
  return typeof pct === "number" ? (pct >= 99.995 ? "100" : pct.toFixed(pct >= 99 ? 2 : 1)) + "% up" : ""
}

function span(ms) {
  const s = Math.max(0, Math.round(ms / 1000))
  if (s < 60) return s + " s"
  const m = Math.round(s / 60)
  if (m < 60) return m + " min"
  const h = Math.floor(m / 60)
  if (h < 48) return h + " h" + (m % 60 ? " " + m % 60 + " min" : "")
  return Math.round(h / 24) + " days"
}

function clock(ms, seconds) {
  return Qt.formatDateTime(new Date(ms), seconds ? "HH:mm:ss" : "HH:mm")
}

function when(ms, now) {
  return now - ms < 20 * 3600000 ? clock(ms) : Qt.formatDateTime(new Date(ms), "ddd d MMM, HH:mm")
}

function curve(points, area, floor) {
  const n = points.length
  if (n < 2) return ""
  const d = [], t = []
  for (let i = 0; i < n - 1; i++) d.push((points[i + 1][1] - points[i][1]) / Math.max(1e-6, points[i + 1][0] - points[i][0]))
  t.push(d[0])
  for (let i = 1; i < n - 1; i++) t.push(d[i - 1] * d[i] <= 0 ? 0 : 2 * d[i - 1] * d[i] / (d[i - 1] + d[i]))
  t.push(d[n - 2])
  const f = v => v.toFixed(2)
  const out = [area ? "M" + f(points[0][0]) + " " + f(floor) + "L" : "M", f(points[0][0]) + " " + f(points[0][1])]
  for (let i = 0; i < n - 1; i++) {
    const a = points[i], b = points[i + 1], third = (b[0] - a[0]) / 3
    out.push("C" + f(a[0] + third) + " " + f(a[1] + t[i] * third) + " " + f(b[0] - third) + " " + f(b[1] - t[i + 1] * third) + " " + f(b[0]) + " " + f(b[1]))
  }
  if (area) out.push("L" + f(points[n - 1][0]) + " " + f(floor) + "Z")
  return out.join("")
}

function pieces(points) {
  const steps = points.slice(1).map((p, i) => p[0] - points[i][0]).sort((a, b) => a - b)
  const widest = 4 * (steps[steps.length >> 1] || 0)
  const out = [[]]
  points.forEach((p, i) => {
    if (i && p[0] - points[i - 1][0] > widest) out.push([])
    out[out.length - 1].push(p)
  })
  return out
}

function ceiling(peak, least) {
  const top = Math.max(least, peak * 1.12)
  const step = Math.pow(10, Math.floor(Math.log10(top)))
  return Math.ceil(top / step * 2) * step / 2
}

function windowed(points, from, to, buckets) {
  if (!points || !points.length || to <= from) return []
  let lo = 0, hi = points.length
  while (lo < hi) {
    const mid = lo + hi >> 1
    if (points[mid][0] < from) lo = mid + 1
    else hi = mid
  }
  const step = Math.max(1, (to - from) / Math.max(2, buckets)), out = []
  let slot = -1, sum = 0, peak = 0, n = 0, last = 0
  const flush = () => {
    if (n) out.push([Math.min(to, Math.max(from, last)), sum / n, peak])
    sum = peak = n = 0
  }
  for (let i = lo; i < points.length && points[i][0] <= to; i++) {
    const p = points[i]
    if (typeof p[1] !== "number") continue
    const s = Math.floor(p[0] / step)
    if (s !== slot) flush()
    slot = s
    sum += p[1]
    peak = Math.max(peak, p[2] || p[1])
    last = p[0]
    n++
  }
  flush()
  return out
}

function nearest(points, at) {
  let best = null
  for (const p of points) if (!best || Math.abs(p[0] - at) < Math.abs(best[0] - at)) best = p
  return best
}

function reading(s, key) {
  const none = { value: "–", unit: "", facts: [], level: "calm" }
  if (!s) return none
  const level = metric => s.status && s.status[metric] ? s.status[metric].level : "calm"
  const heat = (v, metric) => typeof v === "number" ? [{ text: number(v) + "°C", level: level(metric) }] : []
  const plain = (...texts) => texts.filter(Boolean).map(text => ({ text: text, level: "calm" }))
  if (key === "cpu" && s.cpu) {
    const c = s.cpu, fan = (c.fans || []).find(f => f.name === "cpu") || (c.fans || [])[0]
    return {
      value: number(c.pct),
      unit: typeof c.pct === "number" ? "%" : "",
      facts: heat(c.temp, "cpu_temp").concat(plain(c.freq_mhz ? number(c.freq_mhz / 1000, 1) + " GHz" : "", fan ? "fan " + number(fan.rpm) : "", c.load ? "load " + number(c.load[0], 1) : "")),
      level: level("cpu_total")
    }
  }
  if (key === "gpu" && s.gpu) {
    const g = s.gpu
    if (g.state === "missing") return Object.assign(none, { facts: plain("no GPU found") })
    if (g.state === "asleep" || typeof g.pct !== "number") return { value: g.state === "asleep" ? "asleep" : "idle", unit: "", word: true, facts: plain(g.name ? short(g.name) : ""), level: "calm" }
    return {
      value: number(g.pct),
      unit: "%",
      facts: heat(g.temp, "gpu_temp").concat(plain(g.vram_total ? part(g.vram_used, g.vram_total) : "", typeof g.power_w === "number" ? number(g.power_w) + " W" : "")),
      level: level("gpu_util")
    }
  }
  if (key === "mem" && s.mem) return {
    value: number(s.mem.pct),
    unit: "%",
    facts: plain(part(s.mem.used, s.mem.total), s.mem.swap_used > 0 ? "swap " + bytes(s.mem.swap_used) : ""),
    level: level("ram_used_pct")
  }
  if (key === "net" && s.net) {
    const down = amount(s.net.rx)
    return { value: down[0], unit: down[1] ? down[1] + "/s" : "", facts: plain(rate(s.net.tx) + " up", s.net.iface), level: "calm" }
  }
  if (key === "disk" && s.disk_io) {
    const read = amount(s.disk_io.read)
    return { value: read[0], unit: read[1] + "/s", facts: plain(rate(s.disk_io.write) + " written").concat((s.disks || []).map(d => ({ text: d.mount + "  " + number(d.pct) + "% full", level: "calm" }))), level: level("disk_used_pct") }
  }
  const t = (s.targets || []).find(t => "server:" + t.name === key)
  if (!t) return none
  const answers = typeof t.latency_ms === "number"
  return {
    value: answers ? number(t.latency_ms) : t.uptime_pct >= 99.995 ? "100" : number(t.uptime_pct, 2),
    unit: answers ? "ms" : "% up",
    facts: (t.reason ? [{ text: t.reason, level: t.level }] : []).concat(plain(answers ? uptime(t.uptime_pct) : "", typeof t.cert_days === "number" ? "certificate for " + t.cert_days + " days" : "")),
    level: t.level
  }
}

function short(name) {
  return String(name).replace(/NVIDIA |GeForce |AMD |Radeon |Intel(\(R\))? /g, "")
}
