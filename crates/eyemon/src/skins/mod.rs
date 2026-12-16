//! Mood widget skins: the eye, the fire, the bonsai, and yours.
//!
//! A skin turns [`Signals`] into a picture. It gets the signals once a frame
//! ([`MoodWidget::update`]) and draws itself into a rectangle of terminal
//! cells ([`MoodWidget::render`]): which glyph, which color, cell by cell.
//! The preset picks one with `[widget] skin = "…"`, `w` cycles them.
//!
//! To add a skin, implement [`MoodWidget`] in a new file here and add a line
//! to [`SKINS`]. `SKINS.md` at the top of the repository walks through it.

mod bonsai;
mod eye;
mod fire;

use std::path::PathBuf;

use eyemon_core::color::{Color, Rgb};
use eyemon_core::model::Level;
use eyemon_core::preset::{MapSource, ResolvedMapping};
use eyemon_core::signals::Signals;
use eyemon_core::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use bonsai::Bonsai;
pub use bonsai::{FILE as BONSAI_FILE, reset as reset_bonsai};
pub use eye::EyeSkin;
use fire::Fire;

use crate::cursor::{EyeSpot, Look};

/// What a skin is made with: the same for every skin, set once at startup.
#[derive(Debug, Clone, Default)]
pub struct SkinEnv {
    /// Seeds the randomness; fixed in tests.
    pub seed: u64,
    /// `--calm-motion`: less flicker, no idle motion.
    pub calm_motion: bool,
    /// `[eye] shader`.
    pub shader: String,
    /// Where a skin may keep state between runs; `None` keeps nothing
    /// (a simulation, a wallpaper next to the main instance, tests).
    pub state_dir: Option<PathBuf>,
    /// A simulation: skins with a long memory start from a grown-up state.
    pub demo: bool,
}

/// What a skin draws with, each frame.
pub struct RenderCtx<'a> {
    pub theme: &'a Theme,
    /// Cell height divided by cell width (about 2 for most fonts).
    pub aspect: f32,
    /// Two vertical samples per cell with `▀` (needs a 24-bit theme).
    pub half_blocks: bool,
    /// Seconds since start.
    pub t: f64,
}

/// A mood widget skin.
pub trait MoodWidget: Send {
    /// The name presets use: `[widget] skin = "…"`.
    fn name(&self) -> &'static str;

    /// One line under the widget: what drives what, e.g. `flame cpu · sparks net`.
    fn legend(&self, map: &ResolvedMapping) -> String;

    /// Follows the signals over `dt` seconds. Animate by time, not by frames.
    fn update(&mut self, signals: &Signals, dt: f32);

    /// Draws into `area`; cells the skin leaves alone keep the background.
    fn render(&mut self, buf: &mut Buffer, area: Rect, ctx: &RenderCtx<'_>);

    /// Problems worth a line in the events panel, e.g. an unknown option.
    /// Asked once after the skin is made.
    fn take_notes(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// Whether the skin wants the mouse cursor ([`MoodWidget::look`]).
    fn follows_cursor(&self) -> bool {
        false
    }

    /// Where the cursor is, seen from the skin's [`MoodWidget::spot`];
    /// called before [`MoodWidget::update`] when the skin follows the cursor.
    fn look(&mut self, _look: Option<Look>) {}

    /// Where something that follows the cursor sits when drawn in `area`.
    fn spot(&self, _area: Rect, _aspect: f32) -> Option<EyeSpot> {
        None
    }

    /// Keeps state between runs, if the skin has any. Also called on exit.
    fn save(&mut self) {}
}

/// Makes a fresh skin.
pub type MakeSkin = fn(&SkinEnv) -> Box<dyn MoodWidget>;

/// Every built-in skin, by the name presets use. Register a new skin here.
pub const SKINS: &[(&str, MakeSkin)] = &[
    ("eye", |env| Box::new(EyeSkin::new(env))),
    ("fire", |env| Box::new(Fire::new(env))),
    ("bonsai", |env| Box::new(Bonsai::new(env))),
];

/// The skin called `name`, or the eye with a note if there is none.
pub fn skin(name: &str, env: &SkinEnv) -> (Box<dyn MoodWidget>, Vec<String>) {
    let (mut skin, mut notes) = match SKINS.iter().find(|(n, _)| *n == name) {
        Some((_, make)) => (make(env), Vec::new()),
        None => {
            let known: Vec<&str> = SKINS.iter().map(|(n, _)| *n).collect();
            let note = format!(
                "unknown skin `{name}` (known: {}), using eye",
                known.join(", ")
            );
            ((SKINS[0].1)(env), vec![note])
        }
    };
    notes.extend(skin.take_notes());
    (skin, notes)
}

/// The skin after `name` in [`SKINS`], for `w`.
pub fn next(name: &str) -> &'static str {
    let i = SKINS.iter().position(|(n, _)| *n == name).unwrap_or(0);
    SKINS[(i + 1) % SKINS.len()].0
}

/// A short name of a mapped metric, for legends.
pub fn source_label(src: MapSource) -> &'static str {
    match src {
        MapSource::Metric(m) => m.label(),
        MapSource::NetTotal => "net",
    }
}

/// Colors a skin can mix its own hues with: the theme in 24 bits, or `None`
/// when the terminal only has its ANSI palette.
#[derive(Debug, Clone, Copy)]
pub struct Paint {
    pub bg: Rgb,
    pub fg: Rgb,
    pub muted: Rgb,
    /// Status colors by [`Level::index`].
    pub status: [Rgb; 4],
}

impl Paint {
    pub fn of(theme: &Theme) -> Option<Self> {
        theme.rgb.map(|p| Paint {
            bg: p.bg,
            fg: p.fg,
            muted: p.muted,
            status: p.status,
        })
    }

    /// `color` at `brightness` (0..1): dim colors fade into the background.
    pub fn dim(&self, color: Rgb, brightness: f32) -> Color {
        Color::Rgb(self.bg.mix(color, brightness.clamp(0.0, 1.0)))
    }

    pub fn status(&self, level: Level) -> Rgb {
        self.status[level.index()]
    }
}

/// A tiny deterministic xorshift generator, reproducible in tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.max(1))
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Uniform in `0..1`.
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Eases `value` towards `target` at `rate` per second.
pub fn ease(value: &mut f32, target: f32, rate: f32, dt: f32) {
    *value += (target - *value) * (1.0 - (-rate * dt).exp());
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const SOLITUDE: &str = include_str!("../../../../tests/fixtures/themes/solitude.toml");

    pub fn theme() -> Theme {
        Theme::from_omarchy_toml("solitude", SOLITUDE).unwrap()
    }

    pub fn env() -> SkinEnv {
        SkinEnv {
            seed: 7,
            calm_motion: false,
            shader: "proto".into(),
            state_dir: None,
            demo: false,
        }
    }

    /// Renders `skin` into a plain-text picture.
    pub fn picture(skin: &mut dyn MoodWidget, w: u16, h: u16, t: f64) -> String {
        let theme = theme();
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        let ctx = RenderCtx {
            theme: &theme,
            aspect: 2.0,
            half_blocks: false,
            t,
        };
        skin.render(&mut buf, area, &ctx);
        (0..h)
            .map(|y| {
                let line: String = (0..w).map(|x| buf[(x, y)].symbol()).collect();
                line.trim_end().to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn every_skin_draws_into_any_size_without_panicking() {
        let theme = theme();
        let ansi = Theme::ansi();
        for (name, make) in SKINS {
            let mut skin = make(&env());
            assert_eq!(skin.name(), *name);
            for level in [Level::Calm, Level::Alert, Level::Critical, Level::Down] {
                let s = Signals {
                    level,
                    ..Signals::default()
                };
                skin.update(&s, 0.1);
                for (w, h) in [(1, 1), (3, 2), (10, 4), (40, 12), (200, 55)] {
                    for th in [&theme, &ansi] {
                        for half in [false, true] {
                            let area = Rect::new(0, 0, w, h);
                            let mut buf = Buffer::empty(area);
                            let ctx = RenderCtx {
                                theme: th,
                                aspect: 2.0,
                                half_blocks: half,
                                t: 1.0,
                            };
                            skin.render(&mut buf, area, &ctx);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn unknown_skins_fall_back_to_the_eye() {
        let (skin, notes) = super::skin("lava", &env());
        assert_eq!(skin.name(), "eye");
        assert!(notes[0].contains("unknown skin `lava`"), "{notes:?}");
        assert_eq!(next("eye"), "fire");
        assert_eq!(next("fire"), "bonsai");
        assert_eq!(next("bonsai"), "eye");
    }
}
