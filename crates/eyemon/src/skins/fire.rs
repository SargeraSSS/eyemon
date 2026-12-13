//! The fire: the height of the flames is the load, sparks are the flow,
//! smoke is errors, and when the service goes down the fire goes out, leaving
//! embers and one column of smoke.
//!
//! The flames are a teardrop that turbulence tears into tongues: value noise
//! rising through it breaks the edges and the tips, and a slower noise along
//! the base makes some tongues taller than others. Everything is a function of
//! time, so the fire looks the same at any frame rate.

use eyemon_core::color::{Color, Rgb};
use eyemon_core::model::Level;
use eyemon_core::preset::ResolvedMapping;
use eyemon_core::signals::Signals;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::{MoodWidget, Paint, RenderCtx, Rng, SkinEnv, ease, source_label};
use crate::eye::RAMP;
use crate::tui::to_tui;

const EMBER: Rgb = Rgb::new(140, 36, 16);
const RED: Rgb = Rgb::new(220, 64, 22);
const ORANGE: Rgb = Rgb::new(255, 136, 36);
const YELLOW: Rgb = Rgb::new(255, 210, 96);
const WHITE: Rgb = Rgb::new(255, 246, 214);
const WOOD: Rgb = Rgb::new(150, 92, 52);

/// A spark or a puff of smoke, in fractions of the fire area: `x` from the
/// left, `y` from the bottom.
#[derive(Debug, Clone, Copy)]
struct Particle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    age: f32,
    life: f32,
    /// Sway phase, for smoke.
    phase: f32,
}

/// Where the flames stand in an area, in cells.
#[derive(Debug, Clone, Copy)]
struct Shape {
    /// Middle of the base, in columns.
    cx: f32,
    /// Rows above the logs.
    rows: f32,
    /// Flame height in rows.
    height: f32,
    /// Half the width of the base in columns.
    half: f32,
}

impl Shape {
    fn new(area: Rect, aspect: f32, size: f32) -> Self {
        let rows = f32::from(area.height.saturating_sub(1));
        let height = (rows * (0.42 + 0.55 * size)).max(1.0);
        // A flame is about half as wide as it is tall; cells are `aspect` tall.
        let max_half = rows * aspect * 0.3;
        Shape {
            cx: f32::from(area.width) / 2.0,
            rows,
            height,
            half: (max_half * (0.75 + 0.25 * size))
                .min(f32::from(area.width) * 0.2)
                .max(1.5),
        }
    }

    /// The flame top as a fraction of the area height.
    fn top(self) -> f32 {
        self.height / self.rows.max(1.0)
    }
}

pub struct Fire {
    rng: Rng,
    calm: bool,
    seed: f32,
    /// Eased signals.
    load: f32,
    flow: f32,
    errors: f32,
    heat: f32,
    alarm: f32,
    /// 1 while the service is down; eased, so the fire dies down.
    out: f32,
    level: Level,
    /// Fire time: runs faster when the fire is wild, slower with calm motion.
    t: f32,
    /// Flame top as a fraction of the area, from the last frame (for particles).
    top: f32,
    /// Base half-width as a fraction of the area width.
    spread: f32,
    spark_due: f32,
    smoke_due: f32,
    sparks: Vec<Particle>,
    smoke: Vec<Particle>,
}

impl Fire {
    pub fn new(env: &SkinEnv) -> Self {
        Fire {
            rng: Rng::new(env.seed ^ 0xF1E),
            calm: env.calm_motion,
            seed: (env.seed % 997) as f32,
            load: 0.2,
            flow: 0.0,
            errors: 0.0,
            heat: 0.0,
            alarm: 0.0,
            out: 0.0,
            level: Level::Calm,
            t: 0.0,
            top: 0.4,
            spread: 0.15,
            spark_due: 0.0,
            smoke_due: 0.0,
            sparks: Vec::new(),
            smoke: Vec::new(),
        }
    }

    /// The log line under the fire: `(first column, width)`.
    fn logs(w: usize, half: f32) -> (usize, usize) {
        let lw = ((half * 2.8) as usize).clamp(3.min(w), w);
        ((w - lw) / 2, lw)
    }

    /// Heat of the flames at `(x, y)`: `x` in base half-widths from the
    /// middle, `y` in flame heights above the logs. 0..1.
    fn flame(&self, x: f32, y: f32) -> f32 {
        let t = self.t;
        let s = self.seed;
        let lit = 1.0 - self.out;
        // Tongues: some columns burn taller than others, and they wander.
        let tongue = 0.62 + 0.55 * fbm(x * 1.9 + s, t * 0.55, 2);
        let y = y / (tongue * lit).max(0.05);
        if !(0.0..1.0).contains(&y) {
            return 0.0;
        }
        // A teardrop: widest a little above the base, a point at the top.
        let bulge = 1.0 + 0.25 * (1.0 - (y * 3.0 - 0.6).powi(2)).max(0.0);
        let width = (1.0 - y).powf(0.7) * bulge;
        let edge = 1.0 - x.abs() / width.max(1e-3);
        if edge <= 0.0 {
            return 0.0;
        }
        // Turbulence rising through it tears the edges and the tips.
        let wild = 1.0 + 0.7 * self.alarm;
        let turb = fbm(x * 2.4 + s * 0.3, y * 3.2 - t * 2.1 * wild, 3);
        let tear = (turb - 0.45) * (0.45 + 0.9 * y) * wild;
        let core = edge.powf(0.6) * (1.0 - 0.75 * y);
        (core - tear.max(0.0) * 1.1 + 0.1 * (0.5 - turb)).clamp(0.0, 1.0) * lit.max(0.0)
    }

    /// Embers on the logs, glowing on after the fire went out.
    fn ember(&self, x: f32) -> f32 {
        let n = fbm(x * 5.0 + self.seed, self.t * 0.4, 2);
        ((n - 0.55) * 2.2).clamp(0.0, 0.6) * self.out
    }

    fn step_particles(&mut self, dt: f32) {
        let lit = 1.0 - self.out;
        let top = self.top;
        // Sparks: more with more traffic.
        let calm = if self.calm { 0.3 } else { 1.0 };
        self.spark_due += dt * (0.6 + 14.0 * self.flow) * lit * calm;
        while self.spark_due >= 1.0 {
            self.spark_due -= 1.0;
            let x = 0.5 + (self.rng.unit() - 0.5) * self.spread * 1.2;
            self.sparks.push(Particle {
                x,
                y: top * (0.5 + 0.5 * self.rng.unit()),
                vx: (self.rng.unit() - 0.5) * 0.06,
                vy: 0.22 + 0.3 * self.rng.unit(),
                age: 0.0,
                life: 0.8 + 1.4 * self.rng.unit(),
                phase: 0.0,
            });
        }
        // Smoke: errors, or one steady column when the fire is out.
        let rate = 10.0 * self.errors * lit + 8.0 * self.out;
        self.smoke_due += dt * rate;
        while self.smoke_due >= 1.0 {
            self.smoke_due -= 1.0;
            let spread = self.spread * lit + 0.02;
            self.smoke.push(Particle {
                x: 0.5 + (self.rng.unit() - 0.5) * spread,
                y: (top * 0.9).max(0.05),
                vx: 0.01 + 0.02 * self.rng.unit() * lit,
                vy: 0.1 + 0.06 * self.rng.unit(),
                age: 0.0,
                life: 3.0 + 3.0 * self.rng.unit(),
                phase: self.rng.unit() * std::f32::consts::TAU,
            });
        }
        for p in self.sparks.iter_mut().chain(self.smoke.iter_mut()) {
            p.age += dt;
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.phase += dt * 2.2;
        }
        self.sparks.retain(|p| p.age < p.life && p.y < 1.2);
        self.smoke.retain(|p| p.age < p.life && p.y < 1.2);
    }

    /// The color of heat `v`: embers, red, orange, yellow, nearly white.
    fn flame_color(&self, v: f32) -> Rgb {
        let v = (v + 0.12 * self.heat).clamp(0.0, 1.0);
        let stops = [EMBER, RED, ORANGE, YELLOW, WHITE];
        let f = v * (stops.len() - 1) as f32;
        let i = (f.floor() as usize).min(stops.len() - 2);
        stops[i].mix(stops[i + 1], f - i as f32)
    }
}

impl MoodWidget for Fire {
    fn name(&self) -> &'static str {
        "fire"
    }

    fn legend(&self, map: &ResolvedMapping) -> String {
        format!(
            "flame {} · sparks {} · smoke errors",
            source_label(map.load),
            source_label(map.flow)
        )
    }

    fn update(&mut self, s: &Signals, dt: f32) {
        let dt = dt.clamp(0.0, 0.25);
        let (mut load, mut flow) = (s.load.value, s.flow.value);
        // In zen the fire is a campfire that dances to the music, unless
        // something is really wrong.
        if let Some(m) = &s.music
            && s.level < Level::Alert
        {
            load = 0.25 + 0.5 * m.bass + 0.25 * m.kick;
            flow = 0.4 * m.high + 0.6 * m.kick;
        }
        ease(&mut self.load, load, 2.5, dt);
        ease(&mut self.flow, flow, 2.0, dt);
        ease(&mut self.errors, s.errors, 1.5, dt);
        ease(&mut self.heat, s.heat.value, 1.0, dt);
        let alarm = if s.level >= Level::Alert { 1.0 } else { 0.0 };
        ease(&mut self.alarm, alarm, 2.0, dt);
        let out = if s.level == Level::Down { 1.0 } else { 0.0 };
        let rate = if out > self.out { 1.2 } else { 2.5 };
        ease(&mut self.out, out, rate, dt);
        self.level = s.level;
        let pace = if self.calm { 0.4 } else { 1.0 } * (1.0 + 0.5 * self.alarm);
        self.t += dt * pace;
        self.step_particles(dt);
    }

    fn render(&mut self, buf: &mut Buffer, area: Rect, ctx: &RenderCtx<'_>) {
        if area.width < 3 || area.height < 2 {
            return;
        }
        let paint = Paint::of(ctx.theme);
        let shape = Shape::new(area, ctx.aspect, self.load);
        self.top = shape.top();
        self.spread = shape.half / f32::from(area.width);
        let rows = area.height - 1;
        let status = |l: Level| ctx.theme.status(l);
        let tint = |c: Rgb, p: &Paint| c.mix(p.status(Level::Critical), 0.2 * self.alarm);
        for j in 0..rows {
            let y = (shape.rows - (f32::from(j) + 0.5)) / shape.height;
            for i in 0..area.width {
                let x = (f32::from(i) + 0.5 - shape.cx) / shape.half;
                let mut v = self.flame(x, y);
                if j == rows - 1 && x.abs() < 1.3 {
                    v = v.max(self.ember(x));
                }
                if v < 0.04 {
                    continue;
                }
                let ch = RAMP[(v.powf(0.75) * 9.0).round().clamp(1.0, 9.0) as usize];
                let color = match &paint {
                    Some(p) => p.dim(tint(self.flame_color(v), p), 0.55 + 0.45 * v),
                    None if v > 0.6 => status(Level::Alert),
                    None => status(Level::Critical),
                };
                if let Some(cell) = buf.cell_mut((area.x + i, area.y + j)) {
                    cell.set_char(ch).set_fg(to_tui(color));
                }
            }
        }

        // Particles over the flames.
        let place = |p: &Particle| -> Option<(u16, u16)> {
            let col = (p.x * f32::from(area.width)).floor();
            let row = f32::from(rows) - p.y * f32::from(rows);
            if col < 0.0 || row < 0.0 || col >= f32::from(area.width) || row >= f32::from(rows) {
                return None;
            }
            Some((area.x + col as u16, area.y + row as u16))
        };
        for s in &self.smoke {
            let Some(pos) = place(s) else { continue };
            let fade = 1.0 - s.age / s.life;
            let sway = s.phase.sin();
            let ch = if s.age > s.life * 0.7 {
                if sway > 0.0 { '~' } else { '°' }
            } else if sway > 0.0 {
                ')'
            } else {
                '('
            };
            let color = match &paint {
                Some(p) => p.dim(p.muted.mix(p.fg, 0.2), 0.3 + 0.6 * fade),
                None => ctx.theme.muted,
            };
            if let Some(cell) = buf.cell_mut(pos) {
                cell.set_char(ch)
                    .set_fg(to_tui(color))
                    .set_bg(to_tui(ctx.theme.bg));
            }
        }
        for s in &self.sparks {
            let Some(pos) = place(s) else { continue };
            let fade = 1.0 - s.age / s.life;
            let ch = if fade > 0.5 { '*' } else { '.' };
            let color = match &paint {
                Some(p) => p.dim(YELLOW.mix(WHITE, 0.3), 0.4 + 0.6 * fade),
                None => status(Level::Alert),
            };
            if let Some(cell) = buf.cell_mut(pos) {
                cell.set_char(ch)
                    .set_fg(to_tui(color))
                    .set_bg(to_tui(ctx.theme.bg));
            }
        }

        // The logs: /====X======X====\
        let (x0, lw) = Fire::logs(usize::from(area.width), shape.half);
        let y = area.bottom() - 1;
        let wood = match &paint {
            Some(p) if self.level == Level::Down => Color::Rgb(p.muted),
            Some(p) => Color::Rgb(WOOD.mix(p.bg, 0.15)),
            None => ctx.theme.muted,
        };
        for k in 0..lw {
            let ch = match k {
                0 => '/',
                _ if k == lw - 1 => '\\',
                _ if k % 7 == 5 => 'X',
                _ => '=',
            };
            if let Some(cell) = buf.cell_mut((area.x + (x0 + k) as u16, y)) {
                cell.set_char(ch).set_fg(to_tui(wood));
            }
        }
    }
}

/// Smooth value noise in 0..1.
fn noise(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (x - xi, y - yi);
    let h = |i: f32, j: f32| {
        let n = (i * 127.1 + j * 311.7).sin() * 43_758.547;
        n - n.floor()
    };
    let s = |v: f32| v * v * (3.0 - 2.0 * v);
    let (sx, sy) = (s(fx), s(fy));
    let top = h(xi, yi) + (h(xi + 1.0, yi) - h(xi, yi)) * sx;
    let bottom = h(xi, yi + 1.0) + (h(xi + 1.0, yi + 1.0) - h(xi, yi + 1.0)) * sx;
    top + (bottom - top) * sy
}

/// A few octaves of [`noise`], still in 0..1.
fn fbm(x: f32, y: f32, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut f) = (0.0, 1.0, 0.0, 1.0);
    for _ in 0..octaves {
        sum += noise(x * f, y * f) * amp;
        norm += amp;
        amp *= 0.5;
        f *= 2.0;
    }
    sum / norm
}

#[cfg(test)]
mod tests {
    use super::super::tests::{env, picture};
    use super::*;
    use eyemon_core::signals::Channel;

    fn signals(level: Level, load: f32, flow: f32, errors: f32) -> Signals {
        Signals {
            load: Channel {
                value: load,
                nervous: false,
            },
            flow: Channel {
                value: flow,
                nervous: false,
            },
            errors,
            level,
            ..Signals::default()
        }
    }

    /// The fire after `seconds` of `s`, at 30 fps.
    fn burn(s: &Signals, seconds: f32) -> (Fire, String) {
        let mut fire = Fire::new(&env());
        let mut pic = String::new();
        for i in 0..(seconds * 30.0) as usize {
            fire.update(s, 1.0 / 30.0);
            pic = picture(&mut fire, 72, 22, i as f64 / 30.0);
        }
        (fire, pic)
    }

    /// How many rows above the logs have flames in them.
    fn flame_rows(pic: &str) -> usize {
        let lines: Vec<&str> = pic.lines().collect();
        lines[..lines.len() - 1]
            .iter()
            .filter(|l| l.chars().any(|c| "=+*#%@".contains(c)))
            .count()
    }

    #[test]
    fn calm() {
        insta::assert_snapshot!(burn(&signals(Level::Calm, 0.27, 0.2, 0.0), 4.0).1);
    }

    #[test]
    fn alert() {
        insta::assert_snapshot!(burn(&signals(Level::Alert, 0.93, 0.9, 0.4), 4.0).1);
    }

    #[test]
    fn down() {
        insta::assert_snapshot!(burn(&signals(Level::Down, 0.0, 0.0, 1.0), 8.0).1);
    }

    #[test]
    fn more_load_makes_taller_flames() {
        let low = flame_rows(&burn(&signals(Level::Calm, 0.05, 0.0, 0.0), 3.0).1);
        let high = flame_rows(&burn(&signals(Level::Calm, 1.0, 0.0, 0.0), 3.0).1);
        assert!(high > low + 3, "{low} vs {high}");
    }

    #[test]
    fn the_flames_are_narrower_than_the_screen() {
        let pic = burn(&signals(Level::Calm, 0.6, 0.0, 0.0), 2.0).1;
        let widest = pic
            .lines()
            .take(20)
            .map(|l| l.chars().filter(|c| "=+*#%@".contains(*c)).count())
            .max()
            .unwrap();
        assert!(widest < 36, "{widest}\n{pic}");
    }

    #[test]
    fn traffic_makes_sparks_and_errors_make_smoke() {
        let (quiet, _) = burn(&signals(Level::Calm, 0.5, 0.0, 0.0), 3.0);
        let (busy, _) = burn(&signals(Level::Calm, 0.5, 1.0, 0.8), 3.0);
        assert!(busy.sparks.len() > quiet.sparks.len() * 3 + 5);
        assert!(quiet.smoke.is_empty());
        assert!(!busy.smoke.is_empty());
    }

    #[test]
    fn down_puts_the_fire_out() {
        let (fire, pic) = burn(&signals(Level::Down, 0.9, 0.9, 0.0), 8.0);
        assert!(fire.out > 0.99);
        assert!(flame_rows(&pic) <= 2, "{pic}");
        assert!(
            pic.contains('(') || pic.contains(')'),
            "a column of smoke: {pic}"
        );
    }
}
