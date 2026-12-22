import { readFileSync } from "node:fs"
import assert from "node:assert"

const source = readFileSync(new URL("../parts/arrangement.js", import.meta.url), "utf8").replace(".pragma library", "")
const { arrange } = new Function(source + "; return { arrange }")()

const names = ["header", "art", "headline", "cpu", "gpu", "mem", "net", "apps", "band", "timeline"]
const none = { cpu: 0, gpu: 0, mem: 0, net: 0 }
const modes = [
  ["calm", 0, 0, none, none],
  ["overview", 1, 0, none, none],
  ["overview, cpu in trouble", 1, 0, { ...none, cpu: 1 }, none],
  ["investigation", 1, 1, none, { ...none, mem: 1 }],
  ["investigation of a server", 1, 1, none, none]
]
const overlap = (a, b) => Math.min(Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x), Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y))

let failures = []
for (const [mode, open, zoom, lean, picks] of modes) {
  for (let w = 320; w <= 3840; w += 40) {
    for (let h = 480; h <= 2160; h += 40) {
      const at = arrange(w, h, open, zoom, lean, picks)
      const next = arrange(w + 1, h, open, zoom, lean, picks)
      const shown = names.filter(n => at[n].o > 0.02)
      for (const n of shown) {
        const r = at[n]
        if (r.x < -1 || r.y < -1 || r.x + r.w > w + 1 || r.y + r.h > h + 1) failures.push(`${mode} ${w}x${h}: ${n} leaves the screen`)
        for (const key of ["x", "y", "w", "h"]) if (Math.abs(next[n][key] - r[key]) > 12) failures.push(`${mode} ${w}x${h}: ${n}.${key} jumps`)
        for (const m of shown) if (n < m && overlap(r, at[m]) > 2) failures.push(`${mode} ${w}x${h}: ${n} covers ${m} by ${overlap(r, at[m]).toFixed(0)}`)
      }
    }
  }
}
assert.deepEqual(failures.slice(0, 20), [])
