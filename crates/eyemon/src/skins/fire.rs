//! The fire: the height of the flames is the load, sparks are the flow,
//! smoke is errors, and when the service goes down the fire goes out, leaving
//! embers and one column of smoke.
//!
//! The flames are the Doom fire: a grid of heat where every cell takes the
//! heat of the cell below it, a little cooler and a little to the side. The
//! grid steps at a fixed rate whatever the frame rate is.

use eyemon_core::color::{Color, Rgb};
use eyemon_core::model::Level;
use eyemon_core::preset::ResolvedMapping;
use eyemon_core::signals::Signals;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::{MoodWidget, Paint, RenderCtx, Rng, SkinEnv, ease, source_label};
use crate::eye::RAMP;
use crate::tui::to_tui;

/// Grid steps per second.
const STEP_HZ: f32 = 30.0;
/// At most this many steps per frame, so a stall does not freeze the frame.
const MAX_STEPS: u32 = 8;

const EMBER: Rgb = Rgb::new(150, 40, 18);
const RED: Rgb = Rgb::new(214, 72, 24);
const ORANGE: Rgb = Rgb::new(250, 140, 40);
const YELLOW: Rgb = Rgb::new(255, 214, 110);
const WHITE: Rgb = Rgb::new(255, 244, 210);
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

pub struct Fire {
    rng: Rng,
    calm: bool,
    /// Eased signals.
    load: f32,
    flow: f32,
    errors: f32,
    heat: f32,
    alarm: f32,
    /// 1 while the service is down; eased, so the fire dies down.
    out: f32,
    level: Level,
    /// Time not yet stepped, seconds.
    pending: f32,
    spark_due: f32,
    smoke_due: f32,
    /// Heat, row by row from the top, `w × h`.
    grid: Vec<f32>,
    w: usize,
    h: usize,
    sparks: Vec<Particle>,
    smoke: Vec<Particle>,
    flip: bool,
}

impl Fire {
    pub fn new(env: &SkinEnv) -> Self {
        Fire {
            rng: Rng::new(env.seed ^ 0xF1E),
            calm: env.calm_motion,
            load: 0.2,
            flow: 0.0,
            errors: 0.0,
            heat: 0.0,
            alarm: 0.0,
            out: 0.0,
            level: Level::Calm,
            pending: 0.0,
            spark_due: 0.0,
            smoke_due: 0.0,
            grid: Vec::new(),
            w: 0,
            h: 0,
            sparks: Vec::new(),
            smoke: Vec::new(),
            flip: false,
        }
    }

    /// The log line, centered under the fire: `(first column, width)`.
    fn logs(w: usize) -> (usize, usize) {
        let lw = ((w as f32 * 0.55) as usize).clamp(3.min(w), 64.min(w));
        ((w - lw) / 2, lw)
    }

    fn resize(&mut self, w: usize, h: usize) {
        if (w, h) != (self.w, self.h) {
            self.grid = vec![0.0; w * h];
            self.w = w;
            self.h = h;
        }
    }

    /// One step of the grid and the particles; `dt` is one step's time.
    fn step(&mut self, dt: f32) {
        let (w, h) = (self.w, self.h);
        if w == 0 || h == 0 {
            return;
        }
        let (x0, lw) = Fire::logs(w);
        let lit = 1.0 - self.out;
        // The bottom row feeds the fire: hottest in the middle of the logs.
        let source = (0.62 + 0.38 * self.load) * lit;
        for x in 0..w {
            let v = if x >= x0 && x < x0 + lw {
                let edge = ((x - x0) as f32 + 0.5) / lw as f32 * 2.0 - 1.0;
                let taper = 1.0 - edge * edge * edge * edge;
                let flicker = if self.calm {
                    0.95
                } else {
                    0.8 + 0.2 * self.rng.unit()
                };
                // Embers glow on where the fire was.
                let ember = if self.rng.unit() < 0.18 * self.out {
                    0.25 + 0.2 * self.rng.unit()
                } else {
                    0.0
                };
                (source * taper * flicker).max(ember)
            } else {
                0.0
            };
            self.grid[(h - 1) * w + x] = v;
        }
        // Flames reach this many rows on average: more load, taller fire.
        let reach = (h as f32 * (0.28 + 0.62 * self.load) * lit).max(1.5);
        let decay = (source.max(0.3) - 0.08) / reach;
        let wild = 1.0 + 0.6 * self.alarm;
        // Alternate the sweep, or the flames lean to one side.
        self.flip = !self.flip;
        for y in 1..h {
            for k in 0..w {
                let x = if self.flip { w - 1 - k } else { k };
                let below = self.grid[y * w + x];
                let r = if self.calm {
                    0.5 + 0.5 * self.rng.unit()
                } else {
                    self.rng.unit() * 2.0 * wild
                };
                let shift = if self.calm {
                    0
                } else {
                    (self.rng.next_u64() % 3) as isize - 1
                };
                let to = (x as isize + shift).clamp(0, w as isize - 1) as usize;
                let cooled = (below - r * decay).max(0.0);
                self.grid[(y - 1) * w + to] = cooled;
            }
        }
        self.step_particles(dt, reach / h as f32);
    }

    fn step_particles(&mut self, dt: f32, top: f32) {
        let lit = 1.0 - self.out;
        // Sparks: more with more traffic.
        let calm = if self.calm { 0.3 } else { 1.0 };
        self.spark_due += dt * (0.6 + 14.0 * self.flow) * lit * calm;
        while self.spark_due >= 1.0 {
            self.spark_due -= 1.0;
            let x = 0.5 + (self.rng.unit() - 0.5) * 0.35;
            self.sparks.push(Particle {
                x,
                y: top * (0.6 + 0.4 * self.rng.unit()),
                vx: (self.rng.unit() - 0.5) * 0.08,
                vy: 0.25 + 0.3 * self.rng.unit(),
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
            let spread = 0.3 * lit + 0.02;
            self.smoke.push(Particle {
                x: 0.5 + (self.rng.unit() - 0.5) * spread,
                y: (top * 0.85).max(0.05),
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
        self.pending = (self.pending + dt).min(MAX_STEPS as f32 / STEP_HZ);
    }

    fn render(&mut self, buf: &mut Buffer, area: Rect, ctx: &RenderCtx<'_>) {
        if area.width < 3 || area.height < 2 {
            return;
        }
        let paint = Paint::of(ctx.theme);
        let half = ctx.half_blocks && paint.is_some();
        let rows = area.height - 1;
        let sub = if half { 2 } else { 1 };
        self.resize(usize::from(area.width), usize::from(rows) * sub);
        while self.pending >= 1.0 / STEP_HZ {
            self.pending -= 1.0 / STEP_HZ;
            self.step(1.0 / STEP_HZ);
        }

        let status = |l: Level| ctx.theme.status(l);
        let alarm_tint = |c: Rgb, p: &Paint| c.mix(p.status(Level::Critical), 0.25 * self.alarm);
        let w = self.w;
        for j in 0..rows {
            for i in 0..area.width {
                let Some(cell) = buf.cell_mut((area.x + i, area.y + j)) else {
                    continue;
                };
                let at = |row: usize| self.grid[row * w + usize::from(i)];
                match (&paint, half) {
                    (Some(p), true) => {
                        let (top, bottom) = (at(usize::from(j) * 2), at(usize::from(j) * 2 + 1));
                        if top < 0.06 && bottom < 0.06 {
                            continue;
                        }
                        let color = |v: f32| {
                            if v < 0.06 {
                                p.bg
                            } else {
                                p.bg.mix(alarm_tint(self.flame_color(v), p), (v * 1.6).min(1.0))
                            }
                        };
                        cell.set_char('▀')
                            .set_fg(to_tui(Color::Rgb(color(top))))
                            .set_bg(to_tui(Color::Rgb(color(bottom))));
                    }
                    _ => {
                        let v = at(usize::from(j));
                        let ch = RAMP[((v * 1.35).clamp(0.0, 1.0) * 9.0).round() as usize];
                        if ch == ' ' {
                            continue;
                        }
                        let color = match &paint {
                            Some(p) => p.dim(alarm_tint(self.flame_color(v), p), 0.45 + 0.55 * v),
                            None if v > 0.55 => status(Level::Alert),
                            None => status(Level::Critical),
                        };
                        cell.set_char(ch).set_fg(to_tui(color));
                    }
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
        let (x0, lw) = Fire::logs(usize::from(area.width));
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

    /// How many rows from the bottom have flames in them.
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
