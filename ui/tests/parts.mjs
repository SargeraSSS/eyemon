import { readFileSync } from "node:fs"
import assert from "node:assert"

const load = (name, ...exported) => {
  const source = readFileSync(new URL(`../parts/${name}`, import.meta.url), "utf8").replace(".pragma library", "")
  return new Function(`${source}; return { ${exported.join(", ")} }`)()
}

const { palette, contrast, oklch } = load("color.js", "palette", "contrast", "oklch")
const themes = {
  solitude: { background: "#101315", foreground: "#cacccc", accent: "#798186", blue: "#798186", magenta: "#aeaeae", cyan: "#707070" },
  latte: { background: "#eff1f5", foreground: "#4c4f69", accent: "#1e66f5", blue: "#1e66f5", magenta: "#ea76cb", cyan: "#179299" },
  tokyo: { background: "#1a1b26", foreground: "#a9b1d6", accent: "#7aa2f7", blue: "#7aa2f7", magenta: "#ad8ee6", cyan: "#449dab" }
}
for (const [name, colors] of Object.entries(themes)) {
  const p = palette(Object.entries(colors).map(([k, v]) => `${k} = "${v}"`).join("\n"))
  assert.equal(p.light, name === "latte")
  for (const key of ["alert", "critical"]) assert(contrast(p.status[key], p.bg) >= 4.4, `${name} ${key}`)
  assert(contrast(p.dim, p.bg) >= 4.4, `${name} dim`)
  const hues = ["cpu", "gpu", "mem", "net"].map(k => oklch(p.hues[k]).h)
  for (let i = 0; i < 4; i++) for (let j = 0; j < i; j++) {
    const d = Math.abs(hues[i] - hues[j])
    assert(Math.min(d, 360 - d) >= 25, `${name}: hues ${i} and ${j} look alike`)
  }
}
assert.equal(palette("background = nonsense").bg, "#101315")

const { bytes, part, rate, span, windowed, curve, pieces, ceiling, reading } = load("format.js", "bytes", "part", "rate", "span", "windowed", "curve", "pieces", "ceiling", "reading")
assert.equal(bytes(4831838208), "4.8 GB")
assert.equal(bytes(null), "–")
assert.equal(part(4831838208, 6442450944), "4.8 of 6.4 GB")
assert.equal(rate(310000), "310 kB/s")
assert.equal(span(9000000), "2 h 30 min")
assert.equal(ceiling(0, 10), 10)
const points = Array.from({ length: 100 }, (_, i) => [i * 1000, i, i + 1])
const seen = windowed(points, 20000, 59000, 10)
assert(seen.length <= 11 && seen[0][0] >= 20000 && seen.at(-1)[0] === 59000)
assert.deepEqual(windowed([], 0, 1, 10), [])
assert.deepEqual(windowed(points, 0, 5000, 100).map(p => p[1]), [0, 1, 2, 3, 4, 5])
assert.equal(curve([[0, 0]], false, 0), "")
assert(!/NaN|Infinity/.test(curve(seen, true, 100)))

assert.deepEqual(pieces([[0, 1], [1, 1], [2, 1], [20, 1], [21, 1]]).map(p => p.length), [3, 2])
assert.deepEqual(pieces([]), [[]])

const sample = JSON.parse(readFileSync(new URL("../sample.json", import.meta.url), "utf8"))
assert.equal(reading(sample, "cpu").value, "71")
assert.equal(reading(sample, "cpu").facts[0].level, "alert")
assert.equal(reading(sample, "server:api").unit, "ms")
assert.equal(reading({ gpu: { state: "asleep" } }, "gpu").value, "asleep")
assert.equal(reading({ gpu: { state: "idle", pct: null } }, "gpu").value, "idle")
for (const key of ["cpu", "gpu", "mem", "net", "disk", "server:x"]) {
  assert.equal(reading(null, key).value, "–")
  assert.equal(reading({}, key).value, "–")
}
