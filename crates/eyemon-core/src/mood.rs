//! The eye's mood: targets computed from metrics, and the animated state that
//! eases towards them frame by frame.
//!
//! Formulas and rates come from `proto/monitor.html` (see PLAN.md, 5.4, 5.5, 5.7).

use std::time::{Duration, Instant};

use crate::model::{Level, MetricId};
use crate::preset::{MapSource, ResolvedMapping};
use crate::state::Snapshot;

/// Tears start after the system has been critical for this long.
pub const TEARS_AFTER: Duration = Duration::from_secs(10);

/// What the eye should look like, derived from the current metrics.
/// All values are targets; [`Mood::step`] eases towards them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoodTarget {
    /// Pupil radius in eye units.
    pub pupil: f32,
    /// Pulse frequency in Hz.
    pub pulse_hz: f32,
    /// Bloodshot sclera, 0..1.
    pub redness: f32,
    /// Iris rotation speed in rad/s.
    pub spin_speed: f32,
    /// Nervous twitching (saccades, lid tremor), 0..1.
    pub twitch: f32,
    /// Tears, 0..1.
    pub tears: f32,
    /// Alarm waves around the eye, 0..1.
    pub stress: f32,
    /// Lid openness; 0 = closed, 1 = normal, > 1 = wide open.
    pub openness: f32,
    /// Warm tint of the sclera, 0..1.
    pub heat: f32,
    pub gaze: Gaze,
    /// Overall level; shifts the eye color towards the status color.
    pub level: Level,
}

/// Where the eye looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gaze {
    /// Slow idle wandering.
    Wander,
    /// A fixed point in eye units (x right, y down), e.g. towards a panel.
    At { x: f32, y: f32 },
}

impl Default for MoodTarget {
    fn default() -> Self {
        Self::from_basics(0.0, 0.0, 0.0, Level::Calm)
    }
}

impl MoodTarget {
    /// Targets from the metrics available since M1: CPU and RAM in percent,
    /// network in "fraction of the adaptive scale" (0..1).
    pub fn from_basics(cpu_pct: f32, ram_pct: f32, net_frac: f32, level: Level) -> Self {
        let cpu = (cpu_pct / 100.0).clamp(0.0, 1.0);
        let down = level == Level::Down;
        MoodTarget {
            pupil: if down { 0.10 } else { 0.12 + 0.17 * cpu },
            pulse_hz: 0.55 + 1.5 * cpu,
            redness: smoothstep(56.0, 92.0, ram_pct),
            spin_speed: if down {
                0.0
            } else {
                0.25 + 5.0 * net_frac.clamp(0.0, 1.0)
            },
            twitch: 0.0,
            tears: 0.0,
            stress: match level {
                Level::Calm | Level::Down => 0.0,
                Level::Alert => 0.5,
                Level::Critical => 1.0,
            },
            openness: match level {
                Level::Down => 0.0,
                Level::Critical => 1.12,
                _ => 1.0,
            },
            heat: 0.0,
            gaze: if matches!(level, Level::Alert | Level::Critical) {
                Gaze::At { x: -0.2, y: 0.12 }
            } else {
                Gaze::Wander
            },
            level,
        }
    }
}

impl MoodTarget {
    /// The full mapping (PLAN.md, 5.5): metrics drive the eye as the preset says,
    /// the overall level sets stress and openness, and the eye looks towards
    /// the panel of the worst metric.
    pub fn from_snapshot(snap: &Snapshot, map: &ResolvedMapping, now: Instant) -> Self {
        let norm = |src: MapSource| -> f32 {
            let v = match src {
                MapSource::Metric(m) => snap.value(m).map_or(0.0, |v| v / m.scale()),
                MapSource::NetTotal => {
                    let total = snap.value(MetricId::NetRx).unwrap_or(0.0)
                        + snap.value(MetricId::NetTx).unwrap_or(0.0);
                    (f64::from(total) / snap.net_scale_bps) as f32
                }
            };
            v.clamp(0.0, 1.0)
        };
        let nervous = |src: MapSource| match src {
            MapSource::Metric(m) => snap
                .status
                .get(&m)
                .is_some_and(|s| s.anomalous || s.level >= Level::Alert),
            MapSource::NetTotal => [MetricId::NetRx, MetricId::NetTx]
                .iter()
                .any(|m| snap.status.get(m).is_some_and(|s| s.anomalous)),
        };
        let level = snap.level;
        let down = level == Level::Down;
        let any_anomaly = snap.status.values().any(|s| s.anomalous);
        let critical_for = snap
            .level_since
            .filter(|_| level >= Level::Critical)
            .map_or(Duration::ZERO, |since| now.saturating_duration_since(since));

        MoodTarget {
            pupil: if down {
                0.10
            } else {
                0.12 + 0.17 * norm(map.pupil)
            },
            pulse_hz: 0.55 + 1.5 * norm(map.pulse),
            redness: smoothstep(0.56, 0.92, norm(map.redness)),
            spin_speed: if down {
                0.0
            } else {
                0.25 + 5.0 * norm(map.iris_spin)
            },
            twitch: if nervous(map.twitch) { 1.0 } else { 0.0 },
            tears: if critical_for >= TEARS_AFTER {
                1.0
            } else {
                0.0
            },
            stress: match level {
                Level::Calm if any_anomaly => 0.25,
                Level::Calm | Level::Down => 0.0,
                Level::Alert => 0.5,
                Level::Critical => 1.0,
            },
            openness: match level {
                Level::Down => 0.0,
                Level::Critical => 1.12,
                _ => 1.0,
            },
            heat: smoothstep(0.65, 0.90, norm(map.heat)),
            gaze: match (snap.worst, snap.worst_target) {
                (_, Some(_)) if level >= Level::Alert => {
                    let (x, y) = TARGETS_PANEL;
                    Gaze::At { x, y }
                }
                (Some(metric), _) if level >= Level::Alert => {
                    let (x, y) = gaze_towards(metric);
                    Gaze::At { x, y }
                }
                _ => Gaze::Wander,
            },
            level,
        }
    }
}

/// The targets panel, right under the eye.
pub const TARGETS_PANEL: (f32, f32) = (0.0, 0.1);

/// Where the panel of a metric is, seen from the eye (top right of the wide layout).
pub fn gaze_towards(metric: MetricId) -> (f32, f32) {
    match metric {
        MetricId::CpuTotal | MetricId::CpuTemp => (-0.3, -0.05),
        MetricId::GpuUtil | MetricId::GpuTemp | MetricId::GpuPower | MetricId::VramPct => {
            (-0.3, 0.04)
        }
        MetricId::RamPct
        | MetricId::SwapPct
        | MetricId::SwapRate
        | MetricId::DiskFullest
        | MetricId::DiskRead
        | MetricId::DiskWrite => (-0.3, 0.1),
        MetricId::NetRx | MetricId::NetTx => (-0.3, 0.13),
        MetricId::TopProcMem => (0.0, 0.14),
    }
}

/// A falling tear, in eye units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tear {
    pub x: f32,
    pub y: f32,
    pub vy: f32,
}

/// The animated state that the renderer draws.
#[derive(Debug, Clone, PartialEq)]
pub struct Mood {
    pub pupil: f32,
    pub redness: f32,
    pub spin_speed: f32,
    /// Iris rotation angle, radians.
    pub spin: f32,
    pub twitch: f32,
    pub tears: f32,
    pub stress: f32,
    pub openness: f32,
    pub heat: f32,
    /// Pulse phase, radians (wrapped).
    pub phase: f32,
    /// Smoothed gaze in eye units.
    pub gaze_x: f32,
    pub gaze_y: f32,
    /// Saccade offset in eye units.
    pub sac_x: f32,
    pub sac_y: f32,
    /// Openness after blinking and tremor: what the lids actually show.
    pub open_eff: f32,
    /// 0 = calm color, 1 = fully in the status color of `level`.
    pub alarm: f32,
    pub level: Level,
    pub tear_drops: Vec<Tear>,
    blink_at: f64,
    blink_t: Option<f32>,
    sac_at: f64,
    rng: Rng,
}

/// Disables idle motion for people who prefer less animation (`--calm-motion`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Motion {
    pub calm: bool,
}

impl Mood {
    pub fn new(seed: u64) -> Self {
        let t = MoodTarget::default();
        Mood {
            pupil: t.pupil,
            redness: 0.0,
            spin_speed: t.spin_speed,
            spin: 0.0,
            twitch: 0.0,
            tears: 0.0,
            stress: 0.0,
            openness: 1.0,
            heat: 0.0,
            phase: 0.0,
            gaze_x: 0.0,
            gaze_y: 0.0,
            sac_x: 0.0,
            sac_y: 0.0,
            open_eff: 1.0,
            alarm: 0.0,
            level: Level::Calm,
            tear_drops: Vec::new(),
            blink_at: 2.5,
            blink_t: None,
            sac_at: 0.0,
            rng: Rng::new(seed),
        }
    }

    /// Advances the animation by `dt` seconds; `t` is the time since start.
    pub fn step(&mut self, target: &MoodTarget, dt: f32, t: f64, motion: Motion) {
        let dt = dt.clamp(0.0, 0.25);
        let down = target.level == Level::Down;
        let k = |rate: f32| 1.0 - (-rate * dt).exp();

        ease(&mut self.pupil, target.pupil, k(3.0));
        ease(&mut self.redness, target.redness, k(1.5));
        ease(&mut self.spin_speed, target.spin_speed, k(1.2));
        self.spin = (self.spin + self.spin_speed * dt) % std::f32::consts::TAU;
        ease(&mut self.twitch, target.twitch, k(4.0));
        ease(&mut self.tears, target.tears, k(3.0));
        ease(&mut self.stress, target.stress, k(2.0));
        ease(&mut self.heat, target.heat, k(1.0));
        ease(
            &mut self.openness,
            target.openness,
            k(if down { 2.5 } else { 3.0 }),
        );
        let alarm = if target.level >= Level::Alert {
            1.0
        } else {
            0.0
        };
        ease(&mut self.alarm, alarm, k(2.0));
        if target.level != Level::Calm || self.alarm < 0.02 {
            self.level = target.level;
        }
        self.phase =
            (self.phase + dt * std::f32::consts::TAU * target.pulse_hz) % std::f32::consts::TAU;

        let (tx, ty) = match target.gaze {
            Gaze::At { x, y } => (x, y),
            Gaze::Wander if motion.calm => (0.0, 0.0),
            Gaze::Wander => (
                (0.24 * (t * 0.23).sin() + 0.08 * (t * 0.71).sin()) as f32,
                (0.06 * (t * 0.31).sin()) as f32,
            ),
        };
        // With calm motion, a gaze the user causes (the cursor) moves gently.
        let gaze_rate = if motion.calm { 2.0 } else { 4.0 };
        ease(&mut self.gaze_x, tx, k(gaze_rate));
        ease(&mut self.gaze_y, ty, k(gaze_rate));

        if self.twitch > 0.3 && t > self.sac_at && !motion.calm {
            self.sac_x = (self.rng.unit() - 0.5) * 0.2;
            self.sac_y = (self.rng.unit() - 0.5) * 0.09;
            self.sac_at = t + 0.06 + f64::from(self.rng.unit()) * 0.2;
        }
        if self.twitch <= 0.3 {
            let decay = 0.85_f32.powf(dt * 30.0);
            self.sac_x *= decay;
            self.sac_y *= decay;
        }

        if self.blink_t.is_none() && t > self.blink_at {
            self.blink_t = Some(0.0);
        }
        let mut blink = 1.0;
        if let Some(bt) = self.blink_t.as_mut() {
            *bt += dt / 0.2;
            if *bt >= 1.0 {
                self.blink_t = None;
                self.blink_at = t + 2.5 + f64::from(self.rng.unit()) * 4.5;
            } else {
                blink = 1.0 - (std::f32::consts::PI * *bt).sin();
            }
        }
        let tremor = 1.0 - 0.1 * self.twitch * ((t * 31.0).sin() as f32).abs();
        self.open_eff = self.openness * blink * tremor;

        if self.tears > 0.5 && self.rng.unit() < dt * 4.0 {
            let side = if self.rng.unit() < 0.5 { -1.0 } else { 1.0 };
            let x = side * (0.42 + self.rng.unit() * 0.3);
            self.tear_drops.push(Tear {
                x,
                y: 0.48 * (1.0 - x * x) * self.open_eff + 0.03,
                vy: 0.05,
            });
        }
        for tear in &mut self.tear_drops {
            tear.vy += dt * 0.9;
            tear.y += tear.vy * dt;
        }
        self.tear_drops.retain(|tear| tear.y < 3.0);
    }
}

fn ease(value: &mut f32, target: f32, k: f32) {
    *value += (target - *value) * k;
}

/// Hermite smoothstep: 0 below `a`, 1 above `b`.
pub fn smoothstep(a: f32, b: f32, v: f32) -> f32 {
    let x = ((v - a) / (b - a)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// A tiny deterministic xorshift generator: enough for blinking and saccades,
/// and reproducible in tests.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed.max(1))
    }

    /// Uniform in `0..1`.
    fn unit(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(mood: &mut Mood, target: &MoodTarget, seconds: f32, fps: f32) {
        let dt = 1.0 / fps;
        let mut t = 0.0;
        for _ in 0..(seconds * fps) as usize {
            t += f64::from(dt);
            mood.step(target, dt, t, Motion::default());
        }
    }

    #[test]
    fn high_cpu_dilates_the_pupil_within_two_seconds() {
        let mut mood = Mood::new(1);
        let calm = mood.pupil;
        let busy = MoodTarget::from_basics(100.0, 40.0, 0.0, Level::Calm);
        run(&mut mood, &busy, 2.0, 30.0);
        assert!(mood.pupil > calm + 0.15, "{} vs {calm}", mood.pupil);
    }

    #[test]
    fn easing_does_not_depend_on_fps() {
        let target = MoodTarget::from_basics(80.0, 90.0, 0.5, Level::Calm);
        let (mut slow, mut fast) = (Mood::new(1), Mood::new(1));
        run(&mut slow, &target, 1.0, 8.0);
        run(&mut fast, &target, 1.0, 60.0);
        assert!((slow.pupil - fast.pupil).abs() < 1e-3);
        assert!((slow.redness - fast.redness).abs() < 1e-3);
    }

    #[test]
    fn down_closes_the_eye() {
        let mut mood = Mood::new(1);
        run(
            &mut mood,
            &MoodTarget::from_basics(0.0, 0.0, 0.0, Level::Down),
            3.0,
            30.0,
        );
        assert!(mood.open_eff < 0.01, "{}", mood.open_eff);
    }

    #[test]
    fn the_eye_blinks() {
        let mut mood = Mood::new(7);
        let target = MoodTarget::default();
        let mut min_open = f32::MAX;
        let mut t = 0.0;
        for _ in 0..(10 * 60) {
            t += 1.0 / 60.0;
            mood.step(&target, 1.0 / 60.0, t, Motion::default());
            min_open = min_open.min(mood.open_eff);
        }
        assert!(min_open < 0.1, "never blinked: {min_open}");
    }

    #[test]
    fn tears_fall_and_disappear() {
        let mut mood = Mood::new(3);
        let mut target = MoodTarget {
            tears: 1.0,
            ..MoodTarget::default()
        };
        run(&mut mood, &target, 3.0, 30.0);
        assert!(!mood.tear_drops.is_empty());
        target.tears = 0.0;
        run(&mut mood, &target, 6.0, 30.0);
        assert!(mood.tear_drops.is_empty());
    }

    #[test]
    fn redness_follows_ram() {
        assert_eq!(
            MoodTarget::from_basics(0.0, 40.0, 0.0, Level::Calm).redness,
            0.0
        );
        assert_eq!(
            MoodTarget::from_basics(0.0, 95.0, 0.0, Level::Calm).redness,
            1.0
        );
    }

    #[test]
    fn rng_is_uniform_enough() {
        let mut rng = Rng::new(42);
        let n = 10_000;
        let mean: f32 = (0..n).map(|_| rng.unit()).sum::<f32>() / n as f32;
        assert!((mean - 0.5).abs() < 0.02, "{mean}");
    }

    mod mapping {
        use super::super::*;
        use crate::preset::Preset;
        use crate::reading::{Reading, SensorReading, SourceId, SourceMsg, SystemReading};
        use crate::state::StateEngine;

        fn engine() -> StateEngine {
            let mut e = StateEngine::new(100, &Preset::default_preset());
            e.register(SourceId::System, Duration::from_secs(1));
            e.register(SourceId::Sensors, Duration::from_secs(1));
            e
        }

        fn system(cpu: f32, ram: u64) -> Reading {
            Reading::System(SystemReading {
                cpu_pct: cpu,
                ram_total: 100,
                ram_used: ram,
                ..SystemReading::default()
            })
        }

        #[test]
        fn calm_machine() {
            let mut e = engine();
            let t = Instant::now();
            e.on_msg(SourceMsg::Sample {
                source: SourceId::System,
                at: t,
                reading: system(10.0, 40),
            });
            let map = Preset::default_preset().resolved_mapping().unwrap();
            let m = MoodTarget::from_snapshot(&e.snapshot(t), &map, t);
            assert_eq!(m.gaze, Gaze::Wander);
            assert_eq!(m.redness, 0.0);
            assert!((m.pupil - 0.137).abs() < 0.01);
            assert_eq!(m.tears, 0.0);
        }

        #[test]
        fn overheating_cpu_looks_at_the_cpu_panel_and_cries_later() {
            let mut e = engine();
            let t0 = Instant::now();
            for i in 0..25 {
                let s = SensorReading {
                    cpu_temp: Some(99.0),
                    ..SensorReading::default()
                };
                let at = t0 + Duration::from_secs(i);
                e.on_msg(SourceMsg::Sample {
                    source: SourceId::Sensors,
                    at,
                    reading: Reading::Sensors(s),
                });
            }
            let map = Preset::default_preset().resolved_mapping().unwrap();
            let snap = e.snapshot(t0);
            let now = t0 + Duration::from_secs(25);
            let m = MoodTarget::from_snapshot(&snap, &map, now);
            assert_eq!(m.level, Level::Critical);
            assert_eq!(m.gaze, Gaze::At { x: -0.3, y: -0.05 });
            assert_eq!(m.twitch, 1.0, "cpu_temp drives twitching");
            assert_eq!(m.stress, 1.0);
            assert_eq!(m.tears, 0.0, "critical only 5 s ago");
            let later = MoodTarget::from_snapshot(&snap, &map, now + Duration::from_secs(10));
            assert_eq!(later.tears, 1.0);
        }
    }
}
