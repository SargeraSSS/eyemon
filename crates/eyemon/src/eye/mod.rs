//! The eye: a pluggable shader and the rasterizer that turns it into terminal cells.
//!
//! A shader only says how bright a point is and which role its color plays
//! ([`Tint`]); the actual colors come from the theme. That way any shader,
//! including your own, follows the theme and the status colors for free.

mod proto;

pub use proto::ProtoEye;

/// Makes a fresh shader.
pub type MakeShader = fn() -> Box<dyn EyeShader>;

/// Every built-in shader, by the name presets use (`[eye] shader = "…"`).
/// Register a new shader here.
pub const SHADERS: &[(&str, MakeShader)] = &[("proto", || Box::new(ProtoEye::new()))];

/// The shader called `name`, or the first one with a note if there is none.
pub fn shader(name: &str) -> (Box<dyn EyeShader>, Option<String>) {
    match SHADERS.iter().find(|(n, _)| *n == name) {
        Some((_, make)) => (make(), None),
        None => {
            let known: Vec<&str> = SHADERS.iter().map(|(n, _)| *n).collect();
            let note = format!(
                "unknown eye shader `{name}` (known: {}), using proto",
                known.join(", ")
            );
            ((SHADERS[0].1)(), Some(note))
        }
    }
}

use eyemon_core::color::{Color, Rgb};
use eyemon_core::model::Level;
use eyemon_core::mood::Mood;
use eyemon_core::theme::{Mode, Theme};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::tui::to_tui;

/// Density ramp from empty to full, as in the prototype.
pub const RAMP: [char; 10] = [' ', '.', ':', '-', '=', '+', '*', '#', '%', '@'];

/// The role of a color; the theme turns it into an actual color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tint {
    Accent,
    AccentLight,
    Sclera,
    Vessel,
    Lid,
    Highlight,
    Halo,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shade {
    /// 0..1
    pub brightness: f32,
    pub tint: Tint,
}

impl Shade {
    pub fn new(brightness: f32, tint: Tint) -> Self {
        Self { brightness, tint }
    }
}

/// Size of one sample in eye units, and time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameGeom {
    /// Height of one sample row in eye units.
    pub row_h: f32,
    /// Width of one column in eye units.
    pub col_w: f32,
    /// Seconds since start.
    pub t: f64,
}

/// Implement this to draw your own eye.
///
/// Coordinates are in eye units: the eye spans roughly `-1..1` horizontally,
/// `y` grows downwards, and one unit is the same physical length on both axes.
pub trait EyeShader: Send {
    fn name(&self) -> &'static str;
    /// Called once per frame before any [`EyeShader::shade`] call.
    fn begin_frame(&mut self, mood: &Mood, geom: &FrameGeom);
    /// What to draw at `(x, y)`; `None` leaves the cell empty.
    fn shade(&self, x: f32, y: f32) -> Option<Shade>;
}

/// Colors for one frame: the theme adjusted to the mood.
#[derive(Debug, Clone, Copy)]
struct EyePalette {
    bg: Rgb,
    accent: Rgb,
    accent_light: Rgb,
    sclera: Rgb,
    vessel: Rgb,
    lid: Rgb,
    highlight: Rgb,
}

impl EyePalette {
    fn new(theme: &eyemon_core::theme::RgbTheme, mode: Mode, mood: &Mood) -> Self {
        let status = |l: Level| theme.status[l.index()];
        let accent = if mood.level == Level::Down {
            theme.muted
        } else {
            theme.accent.mix(status(mood.level), mood.alarm)
        };
        let highlight = match mode {
            Mode::Dark => theme.fg.mix(Rgb::WHITE, 0.6),
            Mode::Light => theme.fg,
        };
        let sclera = theme
            .fg
            .mix(status(Level::Critical), mood.redness * 0.55)
            .mix(status(Level::Alert), mood.heat * 0.4);
        EyePalette {
            bg: theme.bg,
            accent,
            accent_light: accent.mix(highlight, 0.35),
            sclera,
            vessel: status(Level::Critical),
            lid: accent,
            highlight,
        }
    }

    fn base(&self, tint: Tint) -> Rgb {
        match tint {
            Tint::Accent | Tint::Halo => self.accent,
            Tint::AccentLight => self.accent_light,
            Tint::Sclera => self.sclera,
            Tint::Vessel => self.vessel,
            Tint::Lid => self.lid,
            Tint::Highlight => self.highlight,
        }
    }

    /// Dim colors fade into the background rather than to black.
    fn color(&self, shade: Shade) -> Rgb {
        self.bg.mix(
            self.base(shade.tint),
            0.35 + 0.65 * shade.brightness.clamp(0.0, 1.0),
        )
    }
}

/// Where the eye sits inside an area, in column units.
#[derive(Debug, Clone, Copy)]
pub struct Placement {
    cx: f32,
    cy: f32,
    /// Eye radius in column widths.
    ew: f32,
    aspect: f32,
}

impl Placement {
    pub fn new(area: Rect, aspect: f32) -> Self {
        let (w, h) = (f32::from(area.width), f32::from(area.height));
        Placement {
            cx: w / 2.0,
            cy: h * aspect / 2.0,
            // The halo ring sits at 1.12 / 0.82 ≈ 1.37 eye radii horizontally and
            // 1.12 / 1.55 ≈ 0.72 vertically; keep it inside the area with a small margin.
            ew: (w * 0.35).min(h * aspect * 0.64).max(1.0),
            aspect,
        }
    }

    /// Eye coordinates of a point given in (column, row) cell units.
    pub fn eye_at(self, col: f32, row: f32) -> (f32, f32) {
        (
            (col - self.cx) / self.ew,
            (row * self.aspect - self.cy) / self.ew,
        )
    }

    /// Eye radius in column widths.
    pub fn radius(self) -> f32 {
        self.ew
    }

    /// Cell of a point given in eye units.
    fn cell_at(self, x: f32, y: f32) -> (f32, f32) {
        (self.cx + x * self.ew, (self.cy + y * self.ew) / self.aspect)
    }
}

pub struct EyeView<'a> {
    pub mood: &'a Mood,
    pub theme: &'a Theme,
    /// Cell height divided by cell width (about 2 for most fonts).
    pub aspect: f32,
    pub t: f64,
    /// Two vertical samples per cell with `▀` (needs a 24-bit theme).
    pub half_blocks: bool,
}

/// Draws the eye into `area` of `buf`.
pub fn render(buf: &mut Buffer, area: Rect, shader: &mut dyn EyeShader, view: &EyeView<'_>) {
    if area.is_empty() {
        return;
    }
    let place = Placement::new(area, view.aspect);
    let palette = view
        .theme
        .rgb
        .map(|rgb| EyePalette::new(&rgb, view.theme.mode, view.mood));
    let half = view.half_blocks && palette.is_some();
    let sub = if half { 2.0 } else { 1.0 };
    let geom = FrameGeom {
        row_h: view.aspect / place.ew / sub,
        col_w: 1.0 / place.ew,
        t: view.t,
    };
    shader.begin_frame(view.mood, &geom);

    for j in 0..area.height {
        for i in 0..area.width {
            let col = f32::from(i) + 0.5;
            let Some(cell) = buf.cell_mut((area.x + i, area.y + j)) else {
                continue;
            };
            if let (true, Some(p)) = (half, palette.as_ref()) {
                let sample = |row: f32| {
                    let (x, y) = place.eye_at(col, row);
                    shader.shade(x, y).map(|s| {
                        p.color(Shade {
                            brightness: s.brightness.powf(0.8),
                            ..s
                        })
                    })
                };
                let top = sample(f32::from(j) + 0.25);
                let bottom = sample(f32::from(j) + 0.75);
                if top.is_none() && bottom.is_none() {
                    continue;
                }
                cell.set_char('▀')
                    .set_fg(to_tui(Color::Rgb(top.unwrap_or(p.bg))))
                    .set_bg(to_tui(Color::Rgb(bottom.unwrap_or(p.bg))));
            } else {
                let (x, y) = place.eye_at(col, f32::from(j) + 0.5);
                let Some(shade) = shader.shade(x, y) else {
                    continue;
                };
                let b = shade.brightness.clamp(0.0, 1.0);
                let ch = RAMP[(b * 9.0).round() as usize];
                if ch == ' ' {
                    continue;
                }
                let color = match &palette {
                    Some(p) => Color::Rgb(p.color(shade)),
                    None => ansi_color(view.theme, shade.tint, view.mood),
                };
                cell.set_char(ch).set_fg(to_tui(color));
            }
        }
    }
    draw_tears(buf, area, &place, view, palette.as_ref());
}

fn draw_tears(
    buf: &mut Buffer,
    area: Rect,
    place: &Placement,
    view: &EyeView<'_>,
    palette: Option<&EyePalette>,
) {
    let color = |fade: f32| match palette {
        Some(p) => Color::Rgb(p.bg.mix(p.accent, fade)),
        None => view.theme.accent,
    };
    for tear in &view.mood.tear_drops {
        let (c, r) = place.cell_at(tear.x, tear.y);
        let (c, r) = (c.floor() as i32, r.floor() as i32);
        for (dy, ch, fade) in [(0, '|', 1.0), (1, ':', 0.6), (2, '.', 0.35)] {
            let row = r - dy;
            if c < 0 || row < 0 || c >= i32::from(area.width) || row >= i32::from(area.height) {
                continue;
            }
            if let Some(cell) = buf.cell_mut((area.x + c as u16, area.y + row as u16)) {
                cell.set_char(ch)
                    .set_fg(to_tui(color(fade)))
                    .set_bg(ratatui::style::Color::Reset);
            }
        }
    }
}

/// Colors for the ANSI fallback: no mixing, the terminal palette decides.
fn ansi_color(theme: &Theme, tint: Tint, mood: &Mood) -> Color {
    let eye = if mood.level >= Level::Alert {
        theme.status(mood.level)
    } else {
        theme.accent
    };
    match tint {
        Tint::Accent | Tint::Halo | Tint::Lid => eye,
        Tint::AccentLight | Tint::Highlight => theme.fg,
        Tint::Sclera => theme.muted,
        Tint::Vessel => theme.status(Level::Critical),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eyemon_core::mood::{MoodTarget, Motion};

    const SOLITUDE: &str = include_str!("../../../../tests/fixtures/themes/solitude.toml");

    /// Lets the mood settle on `target`, then renders it as plain text.
    fn frame(target: MoodTarget, seconds: f32) -> String {
        let mut mood = Mood::new(1);
        let mut t: f64 = 0.0;
        for _ in 0..(seconds * 30.0) as usize {
            t += 1.0 / 30.0;
            // Keep the eye open: a blink in the middle of a snapshot is noise.
            mood.step(&target, 1.0 / 30.0, t.min(2.0), Motion { calm: true });
        }
        let theme = Theme::from_omarchy_toml("solitude", SOLITUDE).unwrap();
        let area = Rect::new(0, 0, 72, 22);
        let mut buf = Buffer::empty(area);
        let view = EyeView {
            mood: &mood,
            theme: &theme,
            aspect: 2.0,
            t: 1.0,
            half_blocks: false,
        };
        render(&mut buf, area, &mut ProtoEye::new(), &view);
        (0..area.height)
            .map(|y| {
                let line: String = (0..area.width).map(|x| buf[(x, y)].symbol()).collect();
                line.trim_end().to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn calm() {
        insta::assert_snapshot!(frame(MoodTarget::default(), 3.0));
    }

    #[test]
    fn busy_cpu_dilates_the_pupil() {
        insta::assert_snapshot!(frame(
            MoodTarget::from_basics(100.0, 40.0, 0.0, Level::Calm),
            3.0
        ));
    }

    #[test]
    fn full_ram_turns_the_eye_bloodshot() {
        insta::assert_snapshot!(frame(
            MoodTarget::from_basics(20.0, 95.0, 0.0, Level::Calm),
            6.0
        ));
    }

    #[test]
    fn down_closes_the_eye() {
        insta::assert_snapshot!(frame(
            MoodTarget::from_basics(0.0, 0.0, 0.0, Level::Down),
            4.0
        ));
    }

    #[test]
    fn half_blocks_use_upper_half_glyphs() {
        let mood = Mood::new(1);
        let theme = Theme::from_omarchy_toml("solitude", SOLITUDE).unwrap();
        let area = Rect::new(0, 0, 40, 12);
        let mut buf = Buffer::empty(area);
        let view = EyeView {
            mood: &mood,
            theme: &theme,
            aspect: 2.0,
            t: 0.0,
            half_blocks: true,
        };
        render(&mut buf, area, &mut ProtoEye::new(), &view);
        let content: String = buf.content().iter().map(|c| c.symbol()).collect();
        assert!(content.contains('▀'));
        assert!(
            content
                .chars()
                .all(|c| c == ' ' || c == '▀' || "|:.".contains(c))
        );
    }

    #[test]
    fn ansi_theme_falls_back_to_glyphs() {
        let mood = Mood::new(1);
        let theme = Theme::ansi();
        let area = Rect::new(0, 0, 40, 12);
        let mut buf = Buffer::empty(area);
        let view = EyeView {
            mood: &mood,
            theme: &theme,
            aspect: 2.0,
            t: 0.0,
            half_blocks: true,
        };
        render(&mut buf, area, &mut ProtoEye::new(), &view);
        let content: String = buf.content().iter().map(|c| c.symbol()).collect();
        assert!(!content.contains('▀'));
        assert!(content.contains('@') || content.contains('%'));
    }
}
