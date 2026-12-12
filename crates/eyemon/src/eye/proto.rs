//! The eye from `proto/monitor.html`, ported cell for cell.

use eyemon_core::model::Level;
use eyemon_core::mood::Mood;

use super::{EyeShader, FrameGeom, Shade, Tint};

/// Outer radius of the iris in eye units.
const IRIS_R: f32 = 0.4;

#[derive(Debug, Default)]
pub struct ProtoEye {
    // Per-frame values computed in `begin_frame`.
    open: f32,
    gaze_x: f32,
    gaze_y: f32,
    pupil: f32,
    lid_thickness: f32,
    glint: f32,
    spin: f32,
    redness: f32,
    stress: f32,
    phase: f32,
    down: bool,
    t: f32,
}

impl ProtoEye {
    pub fn new() -> Self {
        Self::default()
    }
}

impl EyeShader for ProtoEye {
    fn name(&self) -> &'static str {
        "proto"
    }

    fn begin_frame(&mut self, mood: &Mood, geom: &FrameGeom) {
        self.open = mood.open_eff;
        self.gaze_x = mood.gaze_x + mood.sac_x * mood.twitch;
        self.gaze_y = mood.gaze_y + mood.sac_y * mood.twitch;
        let beat = mood.phase.sin().max(0.0).powi(6);
        self.pupil = mood.pupil + (0.012 + 0.025 * mood.stress) * beat;
        self.lid_thickness = geom.row_h * 0.95;
        self.glint = (geom.col_w * 1.1).max(0.05);
        self.spin = mood.spin;
        self.redness = mood.redness;
        self.stress = mood.stress;
        self.phase = mood.phase;
        self.down = mood.level == Level::Down;
        // Only the fractional wave position matters, so f32 precision is fine.
        self.t = (geom.t % 1000.0) as f32;
    }

    fn shade(&self, x: f32, y: f32) -> Option<Shade> {
        let o = self.open;
        let ax = x.abs();
        let k = 1.0 - x * x;
        if ax < 1.0 {
            let top = -0.58 * o * k + 0.07 * k * (1.0 - (o * 4.0).min(1.0));
            let bot = 0.48 * o * k;
            let open = o > 0.06;
            // Lid lines are centred on the curve, so they always hit at least one row.
            if (y - top).abs() < self.lid_thickness * 0.6 {
                return Some(Shade::new(if open { 0.95 } else { 0.7 }, Tint::Lid));
            }
            if open && (y - bot).abs() < self.lid_thickness * 0.5 {
                return Some(Shade::new(0.6, Tint::Lid));
            }
            if open && y > top && y < bot {
                return self.inside(x, y, top, bot);
            }
            let (d_top, d_bot) = (top - y, y - bot);
            let lash = ((x + 1.0) * 12.0) % 1.0 < 0.14 && ax < 0.88;
            if o > 0.15 && lash && d_top > 0.0 && d_top < 0.16 {
                return Some(Shade::new(0.25 + 0.4 * (1.0 - d_top / 0.16), Tint::Lid));
            }
            if o <= 0.15 && lash && d_bot > 0.0 && d_bot < 0.14 {
                return Some(Shade::new(0.3, Tint::Lid));
            }
        }
        self.halo(x, y)
    }
}

impl ProtoEye {
    fn inside(&self, x: f32, y: f32, top: f32, bot: f32) -> Option<Shade> {
        let occlusion = ((y - top).min(bot - y) / 0.1).min(1.0);
        let (dx, dy) = (x - self.gaze_x, y - self.gaze_y);
        let r = dx.hypot(dy);
        let pe = self.pupil;
        if r < pe {
            if (dx + pe * 0.42).hypot(dy + pe * 0.42) < self.glint {
                return Some(Shade::new(1.0, Tint::Highlight));
            }
            return None;
        }
        if r < IRIS_R {
            let a = dy.atan2(dx);
            let t = (r - pe) / (IRIS_R - pe);
            let f = 0.5 + 0.5 * (a * 13.0 + self.spin + t * 5.5).sin();
            let mut b = (0.45 + 0.5 * f * (1.0 - t * 0.4)) * (0.85 + 0.15 * (t * 7.5).cos());
            if t > 0.86 {
                b *= 0.45;
            }
            if t < 0.12 {
                b = b.max(0.8);
            }
            let tint = if t < 0.25 {
                Tint::AccentLight
            } else {
                Tint::Accent
            };
            return Some(Shade::new(b * occlusion, tint));
        }
        if self.redness > 0.03 {
            let side = if x < 0.0 { -1.0 } else { 1.0 };
            let ex = (side - x) * side;
            let v = ((y.atan2(ex) * 9.0 + (ex * 10.0).sin() * 1.4).sin()).abs();
            if v < 0.16 * self.redness && ex < 0.7 * self.redness + 0.15 {
                return Some(Shade::new(0.5 + 0.3 * self.redness, Tint::Vessel));
            }
        }
        let b = (0.1 + 0.15 * (1.0 - (x * 0.9).hypot(y * 1.7).min(1.0))) * occlusion + 0.03;
        Some(Shade::new(b, Tint::Sclera))
    }

    fn halo(&self, x: f32, y: f32) -> Option<Shade> {
        let d = (x * 0.82).hypot(y * 1.55);
        if d <= 1.0 {
            return None;
        }
        let rr = 1.12 + 0.035 * self.phase.sin().max(0.0).powi(6);
        let mut b = (-((d - rr).powi(2)) / 0.006).exp() * if self.down { 0.12 } else { 0.28 };
        // Under stress, alarm waves run outwards from the eye.
        if self.stress > 0.02 {
            for q in 0..3 {
                let w = 1.15 + ((self.t * 0.55 + q as f32 / 3.0) % 1.0) * 0.95;
                b += (-((d - w).powi(2)) / 0.004).exp()
                    * self.stress
                    * (1.0 - (w - 1.15) / 0.95)
                    * 0.75;
            }
        }
        (b > 0.07).then(|| Shade::new(b, Tint::Halo))
    }
}
