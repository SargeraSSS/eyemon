//! Theme: colors taken from an Omarchy `colors.toml`, or the terminal's ANSI palette.
//!
//! Decorative colors (background, text, accent) follow the theme. Status colors
//! (calm / alert / critical / down) keep fixed hues so their meaning survives any
//! theme; only their lightness is adapted until they contrast with the background.

use serde::Deserialize;

use crate::color::{Color, Oklch, Rgb};
use crate::model::Level;

/// Minimum contrast of status colors against the background (WCAG AA for text).
pub const STATUS_MIN_CONTRAST: f32 = 4.5;

/// Status colors on dark themes aim a little higher so alarms stand out.
const STATUS_TARGET_CONTRAST_DARK: f32 = 6.0;

/// Fixed status hues in OKLCH degrees: green, amber, red.
const STATUS_HUES: [f32; 3] = [145.0, 75.0, 25.0];
const STATUS_CHROMA: f32 = 0.15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Dark,
    Light,
}

/// Colors resolved for the terminal.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub name: String,
    pub mode: Mode,
    pub bg: Color,
    pub fg: Color,
    pub muted: Color,
    pub accent: Color,
    pub selection: Color,
    /// Indexed by [`Level::index`].
    pub status: [Color; 4],
    /// 24-bit values for gradients and mixing; `None` for the ANSI fallback,
    /// where the terminal decides what the colors look like.
    pub rgb: Option<RgbTheme>,
}

/// The same theme as plain 24-bit colors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RgbTheme {
    pub bg: Rgb,
    pub fg: Rgb,
    pub muted: Rgb,
    pub accent: Rgb,
    pub selection: Rgb,
    pub status: [Rgb; 4],
}

#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error(transparent)]
    Color(#[from] crate::color::ParseRgbError),
    #[error("missing `{0}`")]
    Missing(&'static str),
}

/// The subset of Omarchy's `colors.toml` that eyemon uses. Other keys are ignored.
#[derive(Debug, Deserialize)]
struct OmarchyColors {
    mode: Option<String>,
    background: Option<String>,
    foreground: Option<String>,
    accent: Option<String>,
    muted: Option<String>,
    selection: Option<String>,
}

impl Theme {
    /// The terminal's own palette. Works everywhere, no gradients.
    pub fn ansi() -> Self {
        Theme {
            name: "ansi".to_owned(),
            mode: Mode::Dark,
            bg: Color::Reset,
            fg: Color::Reset,
            muted: Color::Ansi(8),
            accent: Color::Ansi(6),
            selection: Color::Ansi(8),
            status: [
                Color::Ansi(2),
                Color::Ansi(3),
                Color::Ansi(1),
                Color::Ansi(8),
            ],
            rgb: None,
        }
    }

    /// Parses an Omarchy `colors.toml`. Only `background` and `foreground` are required.
    pub fn from_omarchy_toml(name: &str, text: &str) -> Result<Self, ThemeError> {
        let raw: OmarchyColors = toml::from_str(text)?;
        let parse = |v: &Option<String>| v.as_deref().map(str::parse::<Rgb>).transpose();
        let bg = parse(&raw.background)?.ok_or(ThemeError::Missing("background"))?;
        let fg = parse(&raw.foreground)?.ok_or(ThemeError::Missing("foreground"))?;
        let mode = match raw.mode.as_deref() {
            Some("light") => Mode::Light,
            Some("dark") => Mode::Dark,
            _ if bg.luminance() > 0.4 => Mode::Light,
            _ => Mode::Dark,
        };
        let accent = parse(&raw.accent)?.unwrap_or(fg);
        let muted = parse(&raw.muted)?.unwrap_or_else(|| bg.mix(fg, 0.45));
        let selection = parse(&raw.selection)?.unwrap_or_else(|| bg.mix(fg, 0.15));
        Ok(Self::from_rgb(name, mode, bg, fg, muted, accent, selection))
    }

    fn from_rgb(
        name: &str,
        mode: Mode,
        bg: Rgb,
        fg: Rgb,
        muted: Rgb,
        accent: Rgb,
        selection: Rgb,
    ) -> Self {
        let [ok, alert, critical] = STATUS_HUES.map(|h| status_color(h, bg, mode));
        // "Down" is grey by meaning: the theme's muted color, pushed towards the
        // foreground until it is readable.
        let down = readable(muted, fg, bg, 3.0);
        let status = [ok, alert, critical, down];
        let rgb = RgbTheme {
            bg,
            fg,
            muted,
            accent,
            selection,
            status,
        };
        Theme {
            name: name.to_owned(),
            mode,
            bg: Color::Rgb(bg),
            fg: Color::Rgb(fg),
            muted: Color::Rgb(muted),
            accent: Color::Rgb(accent),
            selection: Color::Rgb(selection),
            status: status.map(Color::Rgb),
            rgb: Some(rgb),
        }
    }

    pub fn status(&self, level: Level) -> Color {
        self.status[level.index()]
    }
}

/// A status color with a fixed hue whose lightness is chosen so it reaches
/// the target contrast (at least [`STATUS_MIN_CONTRAST`]) against `bg`, staying as close to mid lightness as possible.
fn status_color(hue: f32, bg: Rgb, mode: Mode) -> Rgb {
    let at = |l: f32| {
        Oklch {
            l,
            c: STATUS_CHROMA,
            h: hue,
        }
        .to_rgb_clipped()
    };
    // On a dark background contrast grows with lightness, on a light one it shrinks.
    let (mut lo, mut hi) = match mode {
        Mode::Dark => (0.45_f32, 1.0_f32),
        Mode::Light => (0.0_f32, 0.7_f32),
    };
    let target = match mode {
        Mode::Dark => STATUS_TARGET_CONTRAST_DARK,
        Mode::Light => STATUS_MIN_CONTRAST,
    };
    let good = |l: f32| at(l).contrast(bg) >= target;
    match mode {
        Mode::Dark if !good(hi) => return at(hi),
        Mode::Light if !good(lo) => return at(lo),
        _ => {}
    }
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        match (mode, good(mid)) {
            (Mode::Dark, true) => hi = mid,
            (Mode::Dark, false) => lo = mid,
            (Mode::Light, true) => lo = mid,
            (Mode::Light, false) => hi = mid,
        }
    }
    match mode {
        Mode::Dark => at(hi),
        Mode::Light => at(lo),
    }
}

/// Moves `color` towards `towards` until it reaches `min` contrast against `bg`.
fn readable(color: Rgb, towards: Rgb, bg: Rgb, min: f32) -> Rgb {
    (0..=20)
        .map(|i| color.mix(towards, i as f32 / 20.0))
        .find(|c| c.contrast(bg) >= min)
        .unwrap_or(towards)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOLITUDE: &str = include_str!("../../../tests/fixtures/themes/solitude.toml");
    const LATTE: &str = include_str!("../../../tests/fixtures/themes/catppuccin-latte.toml");
    const TOKYO: &str = include_str!("../../../tests/fixtures/themes/tokyo-night.toml");

    fn all() -> Vec<Theme> {
        [
            ("solitude", SOLITUDE),
            ("catppuccin-latte", LATTE),
            ("tokyo-night", TOKYO),
        ]
        .into_iter()
        .map(|(n, t)| Theme::from_omarchy_toml(n, t).unwrap())
        .collect()
    }

    #[test]
    fn reads_solitude() {
        let t = Theme::from_omarchy_toml("solitude", SOLITUDE).unwrap();
        assert_eq!(t.mode, Mode::Dark);
        let rgb = t.rgb.unwrap();
        assert_eq!(rgb.bg, "#101315".parse().unwrap());
        assert_eq!(rgb.accent, "#798186".parse().unwrap());
    }

    #[test]
    fn light_mode_is_detected() {
        assert_eq!(
            Theme::from_omarchy_toml("latte", LATTE).unwrap().mode,
            Mode::Light
        );
    }

    #[test]
    fn status_colors_are_readable_in_every_theme() {
        for theme in all() {
            let rgb = theme.rgb.unwrap();
            for (i, c) in rgb.status[..3].iter().enumerate() {
                let contrast = c.contrast(rgb.bg);
                assert!(
                    contrast >= STATUS_MIN_CONTRAST,
                    "{} status {i}: {c} has {contrast}",
                    theme.name
                );
            }
            assert!(rgb.status[3].contrast(rgb.bg) >= 3.0, "{} down", theme.name);
        }
    }

    #[test]
    fn status_hues_keep_their_meaning() {
        for theme in all() {
            let [ok, alert, critical, _] = theme.rgb.unwrap().status;
            assert!(
                ok.g > ok.r && ok.g > ok.b,
                "{}: ok {ok} is not green",
                theme.name
            );
            assert!(
                critical.r > critical.g && critical.r > critical.b,
                "{}: {critical} not red",
                theme.name
            );
            assert!(
                alert.r > alert.b && alert.g > alert.b,
                "{}: alert {alert} not amber",
                theme.name
            );
        }
    }

    #[test]
    fn missing_optional_keys_get_defaults() {
        let t = Theme::from_omarchy_toml("x", "background = \"#000000\"\nforeground = \"#ffffff\"")
            .unwrap();
        let rgb = t.rgb.unwrap();
        assert_eq!(rgb.accent, Rgb::WHITE);
        assert_eq!(t.mode, Mode::Dark);
    }

    #[test]
    fn missing_background_is_an_error() {
        let err = Theme::from_omarchy_toml("x", "foreground = \"#ffffff\"").unwrap_err();
        assert!(matches!(err, ThemeError::Missing("background")));
    }

    #[test]
    fn bad_color_is_an_error() {
        let err = Theme::from_omarchy_toml("x", "background = \"black\"\nforeground = \"#fff\"")
            .unwrap_err();
        assert!(matches!(err, ThemeError::Color(_)));
    }
}
