import QtQuick

Canvas {
  id: root

  required property var theme
  property color hue: theme.fg
  property var frames: []
  property var cores: []
  property int revision: 0
  property real from: 0
  property real to: 1
  property real inset: 0

  onRevisionChanged: requestPaint()
  onFromChanged: requestPaint()
  onHueChanged: requestPaint()
  onWidthChanged: requestPaint()
  onHeightChanged: requestPaint()

  onPaint: {
    const ctx = getContext("2d")
    ctx.reset()
    ctx.translate(inset, 0)
    const wide = width - inset
    const rows = cores.length
    if (!rows || width < 4 || height < rows) return
    const columns = Math.max(12, Math.min(150, Math.floor(wide / 5)))
    const step = (to - from) / columns
    const sums = []
    for (let i = frames.length - 1; i >= 0 && frames[i][0] >= from; i--) {
      if (frames[i][0] > to) continue
      const c = Math.min(columns - 1, Math.floor((frames[i][0] - from) / step))
      const slot = sums[c] || (sums[c] = { n: 0, v: new Array(rows).fill(0) })
      slot.n++
      for (let r = 0; r < rows; r++) slot.v[r] += frames[i][1][r] || 0
    }
    sums[columns - 1] = { n: 1, v: cores }
    const reach = Math.ceil(12000 / step)
    for (let c = columns - 1; c > 0; c--) {
      for (let back = 1; !sums[c] && back <= reach && back <= c; back++) if (sums[c - back] && !sums[c - back].lent) sums[c] = { n: sums[c - back].n, v: sums[c - back].v, lent: true }
    }
    const w = wide / columns, h = height / rows
    const gap = h > 5 ? 1 : 0
    const hot = theme.mix(hue, theme.fg, 0.45)
    for (let c = 0; c < columns; c++) {
      if (!sums[c]) continue
      const age = 0.25 + 0.75 * c / columns
      for (let r = 0; r < rows; r++) {
        const v = Math.max(0, Math.min(1, sums[c].v[r] / sums[c].n / 100))
        const tone = v < 0.75 ? hue : theme.mix(hue, hot, (v - 0.75) * 4)
        ctx.fillStyle = theme.alpha(tone, (0.05 + 0.95 * Math.pow(v, 1.3)) * age)
        ctx.fillRect(c * w, r * h, w - (gap ? 1 : 0), h - gap)
      }
    }
  }
}
