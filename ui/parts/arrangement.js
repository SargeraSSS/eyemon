.pragma library

const METRICS = ["cpu", "gpu", "mem", "net"]

function clamp(v, lo, hi) {
  return Math.max(lo, Math.min(hi, v))
}

function ramp(lo, hi, v) {
  const t = clamp((v - lo) / (hi - lo), 0, 1)
  return t * t * (3 - 2 * t)
}

function mix(a, b, t) {
  return a + (b - a) * t
}

function box(x, y, w, h, o, big) {
  return { x: x, y: y, w: Math.max(0, w), h: Math.max(0, h), o: o === undefined ? 1 : o, big: big || 0 }
}

function blend(a, b, across, down) {
  const t = down === undefined ? across : down
  return box(mix(a.x, b.x, across), mix(a.y, b.y, t), mix(a.w, b.w, across), mix(a.h, b.h, t), mix(a.o, b.o, t), mix(a.big, b.big, across))
}

function blendAll(a, b, across, down) {
  const out = {}
  for (const key in a) out[key] = blend(a[key], b[key], across, down)
  return out
}

function calm(f) {
  const big = Math.min(f.W * 0.074, f.H * 0.17)
  const numbersH = big * 1.2 + f.body * 3.4
  const headH = f.head * 1.3 + f.body * 2.2
  const artH = Math.max(0, f.H - numbersH - headH - f.gap * 2)
  const artW = Math.min(f.W, artH * 1.7)
  const rowW = Math.min(f.W, f.H * 2.4)
  const x = f.x + (f.W - rowW) / 2
  const out = {
    art: box(f.x + (f.W - artW) / 2, f.y, artW, artH, ramp(20, 50, artH)),
    headline: box(f.x, f.y + artH + f.gap, f.W, headH),
    apps: box(f.x + f.W * 0.25, f.y + f.H + f.gap * 2, f.W * 0.5, f.H * 0.25, 0),
    band: box(f.x, f.y + f.H + f.gap * 2, f.W, f.body * 8, 0)
  }
  METRICS.forEach((m, i) => {
    out[m] = box(x + rowW * i / 4, f.y + f.H - numbersH, rowW / 4 - f.gap * 0.5, numbersH, 1, big)
  })
  return out
}

function share(lean, a, b, base) {
  return base + 0.12 * ((lean[a] || 0) - (lean[b] || 0))
}

function overviewWide(f, lean) {
  const bandH = f.body * 9.2
  const side = f.W * 0.29
  const g = f.pad * 1.3
  const H = f.H - bandH - f.gap * 1.6
  const midX = f.x + side + g
  const midW = f.W - 2 * (side + g)
  const headH = f.head * 1.3 + f.body * 2.2
  const artH = (H - headH) * 0.54
  const left = share(lean, "cpu", "mem", 0.56)
  const right = share(lean, "gpu", "net", 0.5)
  const cell = (x, y, h) => box(x, y, side, h, 1, Math.min(side * 0.2, H * 0.105))
  const appsY = f.y + artH + headH + f.gap * 1.6
  return {
    art: box(midX, f.y, midW, artH),
    headline: box(midX, f.y + artH + f.gap * 0.6, midW, headH),
    apps: box(midX, appsY, midW, f.y + H - appsY),
    band: box(f.x, f.y + f.H - bandH, f.W, bandH),
    cpu: cell(f.x, f.y, H * left - f.gap),
    mem: cell(f.x, f.y + H * left + f.gap * 0.4, H * (1 - left) - f.gap * 0.4),
    gpu: cell(f.x + f.W - side, f.y, H * right - f.gap),
    net: cell(f.x + f.W - side, f.y + H * right + f.gap * 0.4, H * (1 - right) - f.gap * 0.4)
  }
}

function overviewTall(f, lean) {
  const bandH = Math.min(f.body * 9.2, f.H * 0.17)
  const headH = f.head * 1.3 + f.body * 2.2
  const free = f.H - bandH - headH - f.gap * 4
  const artH = free * 0.25
  const gridH = free * 0.49
  const appsH = free * 0.26
  const gridY = f.y + artH + headH + f.gap * 1.6
  const cellW = (f.W - f.gap * 1.4) / 2
  const top = 0.54 + 0.06 * ((lean.cpu || 0) + (lean.gpu || 0) - (lean.mem || 0) - (lean.net || 0))
  const cell = (col, y, h) => box(f.x + col * (cellW + f.gap * 1.4), y, cellW, h, 1, Math.min(cellW * 0.2, gridH * 0.16))
  const lowY = gridY + gridH * top + f.gap * 0.4
  const lowH = gridH * (1 - top) - f.gap * 0.4
  return {
    art: box(f.x, f.y, f.W, artH),
    headline: box(f.x, f.y + artH + f.gap * 0.6, f.W, headH),
    apps: box(f.x, gridY + gridH + f.gap * 1.2, f.W, appsH),
    band: box(f.x, f.y + f.H - bandH, f.W, bandH),
    cpu: cell(0, gridY, gridH * top - f.gap * 0.4),
    gpu: cell(1, gridY, gridH * top - f.gap * 0.4),
    mem: cell(0, lowY, lowH),
    net: cell(1, lowY, lowH)
  }
}

function slotCount(picks) {
  return METRICS.length - METRICS.reduce((sum, m) => sum + (picks[m] || 0), 0)
}

function zoomWide(f, picks) {
  const n = slotCount(picks)
  const topH = Math.max(f.H * 0.17, f.body * 6.5)
  const appsW = Math.max(f.W * 0.24, Math.min(f.body * 23, f.W * 0.34))
  const g = f.pad * 1.3
  const slotW = f.W * 0.125
  const y = f.y + topH + f.gap * 1.6
  const h = f.H - topH - f.gap * 1.6
  const artW = topH * 1.4
  const slots = f.x + f.W - slotW * n
  return zoomed(f, picks, {
    art: box(f.x, f.y, artW, topH),
    headline: box(f.x + artW + f.gap, f.y, slots - f.x - artW - f.gap * 3, topH),
    apps: box(f.x + f.W - appsW, y, appsW, h),
    band: box(f.x, f.y + f.H + f.gap, f.W, f.body * 8, 0)
  }, box(f.x, y, f.W - appsW - g, h, 1, f.H * 0.13), i => box(slots + slotW * i, f.y, slotW - f.gap, topH, 1, Math.min(slotW * 0.24, topH * 0.3)))
}

function zoomTall(f, picks) {
  const n = slotCount(picks)
  const headH = f.head * 1.3 + f.body * 2.2
  const artH = f.H * 0.13
  const big = Math.min(f.W * 0.06, f.H * 0.05)
  const slotH = big * 1.2 + f.body * 3.4
  const slotY = f.y + artH + headH + f.gap * 1.4
  const y = slotY + slotH + f.gap
  const appsH = f.H * 0.2
  return zoomed(f, picks, {
    art: box(f.x, f.y, f.W, artH),
    headline: box(f.x, f.y + artH + f.gap * 0.6, f.W, headH),
    apps: box(f.x, f.y + f.H - appsH, f.W, appsH),
    band: box(f.x, f.y + f.H + f.gap, f.W, f.body * 8, 0)
  }, box(f.x, y, f.W, f.y + f.H - appsH - f.gap - y, 1, f.H * 0.08), i => box(f.x + f.W * i / n, slotY, f.W / n - f.gap * 0.5, slotH, 1, big))
}

function zoomed(f, picks, out, full, slot) {
  let taken = 0
  METRICS.forEach(m => {
    const p = picks[m] || 0
    out[m] = blend(slot(taken), full, p)
    taken += 1 - p
  })
  out.subject = full
  return out
}

function arrange(w, h, open, zoom, lean, picks) {
  const small = Math.min(w, h)
  const body = 8.6 + 0.0055 * Math.sqrt(w * h)
  const pad = 7 + 0.031 * small
  const f = { x: pad, W: Math.max(1, w - 2 * pad), pad: pad, body: body, gap: 5 + 0.016 * small }
  const header = box(pad, pad * 0.7, f.W, body * 1.6)
  const timeline = box(pad, h - pad * 0.6 - body * 2.9, f.W, body * 2.9)
  f.y = header.y + header.h + f.gap * 1.2
  f.H = Math.max(1, timeline.y - f.gap - f.y)
  f.head = Math.max(body * 1.3, Math.min(f.W * 0.045, f.H * 0.048))
  const across = ramp(0.95, 1.15, w / h)
  const down = ramp(1.13, 1.33, w / h)
  const a = calm(f)
  const b = blendAll(overviewTall(f, lean), overviewWide(f, lean), across, down)
  const c = blendAll(zoomTall(f, picks), zoomWide(f, picks), across, down)
  const subject = c.subject
  delete c.subject
  const out = blendAll(blendAll(a, b, open), c, zoom)
  out.subject = subject
  out.header = header
  out.timeline = timeline
  out.body = body
  out.head = mix(f.head * mix(1, 0.8, open), f.head * 0.8, zoom)
  out.pad = pad
  out.gap = f.gap
  out.wide = down
  return out
}
