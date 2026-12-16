//! The zen scene: aurora and stars, ripples from beats, the eye on top, and
//! the spectrum along the bottom.

use eyemon_core::color::{Color, Rgb};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Line;

use super::to_tui;
use super::widgets::fg;
use crate::app::State;
use crate::eye::{Placement, RAMP};
use crate::zen::RIPPLE_S;

/// Partial blocks for the spectrum.
const FILL: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// A stable pseudo-random value in 0..1 for a cell.
fn hash(i: u16, j: u16) -> f32 {
    let s = (f32::from(i) * 127.1 + f32::from(j) * 311.7).sin() * 43_758.547;
    s - s.floor()
}

/// What lights a cell of the sky.
enum Sky {
    /// `up`: 0 at the base of the aurora, 1 at its top.
    Aurora {
        up: f32,
    },
    Star,
}

/// The sky at eye coordinates `(x, y)`: brightness and what it is.
/// `round`: a dark field around the middle, for a round skin such as the eye.
#[allow(clippy::too_many_arguments)]
fn sky(i: u16, j: u16, x: f32, y: f32, t: f32, mid: f32, high: f32, round: bool) -> (f32, Sky) {
    let w = (x * 1.6 + t * 0.22 + 1.3 * (x * 0.7 - t * 0.13).sin()).sin();
    let base = -0.72 + 0.13 * w - 0.1 * mid;
    let dy = y - base;
    let mut b = if dy < 0.0 {
        (dy * (2.6 - 1.2 * mid)).exp()
    } else {
        (-dy * 16.0).exp()
    };
    let streak = 0.5 + 0.5 * (x * 7.0 + t * 0.5 + w * 2.4).sin();
    b *= streak * streak * (0.3 + 0.65 * mid + 0.1 * (t * 0.3 + x).sin());
    let up = (-dy * 0.9).clamp(0.0, 1.0);
    let mut out = (b, Sky::Aurora { up });
    let h = hash(i, j);
    if h < 0.03 && y < 0.45 {
        let twinkle = 0.6 + 0.4 * (t * (1.0 + h * 60.0) + h * 90.0).sin();
        let s = 0.2 + 0.4 * hash(i + 7, j) * twinkle + high * 1.2 * hash(i, j + 3);
        if s > b {
            out = (s, Sky::Star);
        }
    }
    // A dark field around the eye, so it reads against the aurora.
    let e = (x * 0.95).hypot(y * 1.9);
    if round && e < 1.2 {
        out.0 *= ((e - 0.98) / 0.22).clamp(0.0, 1.0);
    }
    out
}

pub fn draw(buf: &mut Buffer, area: Rect, state: &mut State) {
    if area.height < 3 || area.width < 10 {
        return;
    }
    ratatui::widgets::Widget::render(ratatui::widgets::Clear, area, buf);
    let theme = &state.theme;
    let scene = &state.zen;
    let t = state.t as f32;
    let [caption, scene_area, bars] = [
        Rect { height: 1, ..area },
        Rect {
            y: area.y + 1,
            height: area.height - 2,
            ..area
        },
        Rect {
            y: area.bottom() - 1,
            height: 1,
            ..area
        },
    ];

    // Colors: the aurora runs from the accent to a lighter accent, stars in fg.
    let rgb = theme.rgb;
    let paint = |b: f32, kind: &Sky| -> Color {
        match (rgb, kind) {
            (Some(p), Sky::Aurora { up }) => {
                let top: Rgb = p.accent.mix(p.fg, 0.55);
                Color::Rgb(p.bg.mix(p.accent.mix(top, *up), (b * 1.4).min(1.0)))
            }
            (Some(p), Sky::Star) => Color::Rgb(p.bg.mix(p.fg, b.min(1.0))),
            (None, Sky::Aurora { .. }) => theme.accent,
            (None, Sky::Star) => theme.fg,
        }
    };

    // A smaller eye, a little below the middle, leaves the sky to the aurora.
    let eye_h = (scene_area.height * 11 / 20).max(3);
    let eye_area = Rect {
        y: scene_area.y + (scene_area.height * 58 / 100).saturating_sub(eye_h / 2),
        height: eye_h,
        ..scene_area
    };
    let place = Placement::new(eye_area, state.aspect);
    // Rings and a dark field suit a skin with a middle, like the eye.
    let round = state.widget.spot(eye_area, state.aspect).is_some();
    let row0 = f32::from(eye_area.y - scene_area.y);
    let cell_w = 1.0 / place.radius();
    for j in 0..scene_area.height {
        for i in 0..scene_area.width {
            let (x, y) = place.eye_at(f32::from(i) + 0.5, f32::from(j) + 0.5 - row0);
            let (mut b, mut kind) = sky(i, j, x, y, t, scene.mid, scene.high, round);
            // Ripples: rings leaving the eye on each beat.
            let e = (x * 0.95).hypot(y * 1.9);
            // The newest few only, faint and fading fast: a hint of the beat.
            for r in scene.ripples.iter().rev().take(if round { 4 } else { 0 }) {
                let age = (state.t - r.born) as f32;
                let radius = 1.05 + age * 1.1;
                let left = 1.0 - age / RIPPLE_S as f32;
                let fade = r.strength * 0.5 * left * left;
                if (e - radius).abs() < cell_w * 0.8 && fade > b {
                    b = fade;
                    kind = Sky::Aurora { up: 0.8 };
                }
            }
            let ch = RAMP[((b.clamp(0.0, 1.0)) * 9.0).round() as usize];
            if ch == ' ' {
                continue;
            }
            if let Some(cell) = buf.cell_mut((scene_area.x + i, scene_area.y + j)) {
                cell.set_char(ch).set_fg(to_tui(paint(b, &kind)));
            }
        }
    }

    let ctx = crate::skins::RenderCtx {
        theme: &state.theme,
        aspect: state.aspect,
        half_blocks: state.half_blocks,
        t: state.t,
    };
    state.eye_spot = state.widget.spot(eye_area, state.aspect);
    state.widget.render(buf, eye_area, &ctx);

    let theme = &state.theme;
    let scene = &state.zen;
    let text = match &scene.silent_reason {
        Some(why) => format!(" zen · silence: {why}"),
        None if scene.source.is_empty() => " zen · listening…".to_owned(),
        None => format!(" zen · {}", scene.source),
    };
    // A wallpaper is only the picture.
    if !state.wallpaper {
        buf.set_line(
            caption.x,
            caption.y,
            &Line::styled(text, fg(theme.muted)),
            caption.width,
        );
    }

    let n = scene.spectrum.len().max(1);
    for c in 0..bars.width {
        let v = scene.spectrum[usize::from(c) * n / usize::from(bars.width)];
        if v < 0.02 {
            continue;
        }
        let ch = FILL[((v * 7.0).round() as usize).min(7)];
        let color = match rgb {
            Some(p) => Color::Rgb(p.bg.mix(p.accent, 0.35 + 0.65 * v)),
            None => theme.accent,
        };
        if let Some(cell) = buf.cell_mut((bars.x + c, bars.y)) {
            cell.set_char(ch).set_fg(to_tui(color));
        }
    }
}
