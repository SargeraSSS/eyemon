.pragma library

function rgb(hex) {
  const n = parseInt(hex.slice(1), 16)
  return [(n >> 16 & 255) / 255, (n >> 8 & 255) / 255, (n & 255) / 255]
}

function linear(v) {
  return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4)
}

function gamma(v) {
  const c = Math.max(0, Math.min(1, v))
  return c <= 0.0031308 ? c * 12.92 : 1.055 * Math.pow(c, 1 / 2.4) - 0.055
}

function hex(c) {
  return "#" + c.map(v => Math.round(Math.max(0, Math.min(1, v)) * 255).toString(16).padStart(2, "0")).join("")
}

function oklch(color) {
  const [r, g, b] = rgb(color).map(linear)
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
  const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s
  const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s
  return { l: 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s, c: Math.hypot(A, B), h: (Math.atan2(B, A) * 180 / Math.PI + 360) % 360 }
}

function fromOklch(L, C, H) {
  const a = C * Math.cos(H * Math.PI / 180), b = C * Math.sin(H * Math.PI / 180)
  const l = Math.pow(L + 0.3963377774 * a + 0.2158037573 * b, 3)
  const m = Math.pow(L - 0.1055613458 * a - 0.0638541728 * b, 3)
  const s = Math.pow(L - 0.0894841775 * a - 1.291485548 * b, 3)
  return hex([
    gamma(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
    gamma(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
    gamma(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s)
  ])
}

function luminance(color) {
  const [r, g, b] = rgb(color).map(linear)
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

function contrast(a, b) {
  const x = luminance(a), y = luminance(b)
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05)
}

function mixed(a, b, t) {
  const x = rgb(a), y = rgb(b)
  return hex(x.map((v, i) => v + (y[i] - v) * t))
}

function readable(color, towards, bg, least) {
  for (let i = 0; i <= 20; i++) {
    const c = mixed(color, towards, i / 20)
    if (contrast(c, bg) >= least) return c
  }
  return towards
}

function status(hue, bg, light) {
  for (let i = 0; i <= 50; i++) {
    const c = fromOklch(light ? 0.68 - i * 0.01 : 0.6 + i * 0.008, 0.15, hue)
    if (contrast(c, bg) >= (light ? 4.5 : 6)) return c
  }
  return light ? "#000000" : "#ffffff"
}

function hues(own, bg, light) {
  const taken = []
  const free = h => taken.every(t => Math.min((h - t + 360) % 360, (t - h + 360) % 360) >= 28)
  const pick = (candidates, fallback) => {
    let c = candidates.find(v => v && oklch(v).c >= 0.045 && contrast(v, bg) >= 3 && free(oklch(v).h))
    if (!c) {
      let h = fallback
      for (let i = 0; i < 12 && !free(h); i++) h = (h + 30) % 360
      c = fromOklch(light ? 0.52 : 0.76, light ? 0.12 : 0.105, h)
    }
    taken.push(oklch(c).h)
    return c
  }
  const cpu = pick([own.accent, own.blue, own.bright_blue], 238)
  const gpu = pick([own.magenta, own.bright_magenta], 302)
  const mem = pick([own.cyan, own.bright_cyan], 190)
  const net = pick([own.blue], 345)
  return { cpu: cpu, gpu: gpu, mem: mem, net: net, eye: cpu }
}

function palette(text) {
  const own = {}
  for (const line of String(text || "").split("\n")) {
    const m = line.match(/^\s*([A-Za-z0-9_]+)\s*=\s*["'](#[0-9A-Fa-f]{6})["']/)
    if (m) own[m[1]] = m[2]
  }
  const bg = own.background || own.color0 || "#101315"
  const fg = own.foreground || own.color7 || "#cacccc"
  const light = luminance(bg) > luminance(fg)
  return {
    bg: bg,
    fg: fg,
    light: light,
    accent: own.accent || fg,
    dim: readable(mixed(fg, bg, 0.36), fg, bg, 4.5),
    faint: readable(mixed(fg, bg, 0.62), fg, bg, 2.4),
    hues: hues(own, bg, light),
    status: { alert: status(75, bg, light), critical: status(25, bg, light), down: readable(mixed(fg, bg, 0.5), fg, bg, 3) }
  }
}
