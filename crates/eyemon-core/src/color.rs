//! Colors: sRGB values, OKLab/OKLCH conversion and WCAG contrast.
//!
//! OKLab formulas follow Björn Ottosson, "A perceptual color space for image processing".

use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// A color as the terminal sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Color {
    /// The terminal's default foreground or background.
    Reset,
    /// One of the 16 (or 256) palette entries of the terminal.
    Ansi(u8),
    /// A 24-bit color.
    Rgb(Rgb),
}

impl Rgb {
    pub const BLACK: Rgb = Rgb::new(0, 0, 0);
    pub const WHITE: Rgb = Rgb::new(255, 255, 255);

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Linear interpolation in sRGB: `t = 0` gives `self`, `t = 1` gives `other`.
    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let m = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
        Rgb::new(m(self.r, other.r), m(self.g, other.g), m(self.b, other.b))
    }

    /// WCAG relative luminance, 0 (black) to 1 (white).
    pub fn luminance(self) -> f32 {
        let [r, g, b] = self.linear();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// WCAG contrast ratio between two colors, 1 to 21.
    pub fn contrast(self, other: Rgb) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn linear(self) -> [f32; 3] {
        [self.r, self.g, self.b].map(|c| srgb_to_linear(f32::from(c) / 255.0))
    }

    pub fn to_oklch(self) -> Oklch {
        let [r, g, b] = self.linear();
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        let ll = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
        let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
        let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
        Oklch {
            l: ll,
            c: a.hypot(bb),
            h: bb.atan2(a).to_degrees().rem_euclid(360.0),
        }
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is not a #rrggbb color")]
pub struct ParseRgbError(String);

impl FromStr for Rgb {
    type Err = ParseRgbError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParseRgbError(s.to_owned());
        let hex = s.trim().strip_prefix('#').ok_or_else(err)?;
        if hex.len() != 6 || !hex.is_ascii() {
            return Err(err());
        }
        let p = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| err());
        Ok(Rgb::new(p(0)?, p(2)?, p(4)?))
    }
}

/// OKLCH: perceptual lightness (0..1), chroma (0..~0.37) and hue in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Oklch {
    pub l: f32,
    pub c: f32,
    pub h: f32,
}

impl Oklch {
    /// Converts to sRGB, or `None` if the color is outside the sRGB gamut.
    pub fn to_rgb(self) -> Option<Rgb> {
        let (a, b) = (
            self.c * self.h.to_radians().cos(),
            self.c * self.h.to_radians().sin(),
        );
        let l = (self.l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m = (self.l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s = (self.l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        let r = 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s;
        let g = -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s;
        let bl = -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s;
        const EPS: f32 = 1e-4;
        let ok = |v: f32| (-EPS..=1.0 + EPS).contains(&v);
        (ok(r) && ok(g) && ok(bl)).then(|| {
            let c = |v: f32| (linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8;
            Rgb::new(c(r), c(g), c(bl))
        })
    }

    /// Like [`Oklch::to_rgb`], but lowers chroma until the color fits into sRGB.
    pub fn to_rgb_clipped(self) -> Rgb {
        let mut c = self.c;
        loop {
            if let Some(rgb) = (Oklch { c, ..self }).to_rgb() {
                return rgb;
            }
            if c <= 0.0 {
                // Lightness alone is always in gamut once clamped.
                let v = (self.l.clamp(0.0, 1.0).powi(3).min(1.0)).clamp(0.0, 1.0);
                let g = (linear_to_srgb(v) * 255.0).round() as u8;
                return Rgb::new(g, g, g);
            }
            c = (c - 0.005).max(0.0);
        }
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex() {
        assert_eq!("#ff3b47".parse::<Rgb>().unwrap(), Rgb::new(255, 59, 71));
        assert_eq!(" #101315 ".parse::<Rgb>().unwrap(), Rgb::new(16, 19, 21));
        assert!("ff3b47".parse::<Rgb>().is_err());
        assert!("#ff3b4".parse::<Rgb>().is_err());
        assert!("#gg0000".parse::<Rgb>().is_err());
    }

    #[test]
    fn contrast_extremes() {
        assert!((Rgb::BLACK.contrast(Rgb::WHITE) - 21.0).abs() < 0.01);
        assert!((Rgb::WHITE.contrast(Rgb::WHITE) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn oklch_round_trip() {
        for rgb in [
            Rgb::new(255, 59, 71),
            Rgb::new(16, 19, 21),
            Rgb::new(122, 162, 247),
            Rgb::WHITE,
        ] {
            let back = rgb.to_oklch().to_rgb().unwrap();
            let close = |a: u8, b: u8| a.abs_diff(b) <= 1;
            assert!(
                close(rgb.r, back.r) && close(rgb.g, back.g) && close(rgb.b, back.b),
                "{rgb} → {back}"
            );
        }
    }

    #[test]
    fn out_of_gamut_is_clipped() {
        let vivid = Oklch {
            l: 0.9,
            c: 0.35,
            h: 25.0,
        };
        assert!(vivid.to_rgb().is_none());
        let clipped = vivid.to_rgb_clipped();
        assert!(
            clipped.r >= clipped.g && clipped.r >= clipped.b,
            "{clipped}"
        );
    }

    #[test]
    fn mix_endpoints() {
        let a = Rgb::new(0, 100, 200);
        assert_eq!(a.mix(Rgb::WHITE, 0.0), a);
        assert_eq!(a.mix(Rgb::WHITE, 1.0), Rgb::WHITE);
        assert_eq!(Rgb::BLACK.mix(Rgb::WHITE, 0.5), Rgb::new(128, 128, 128));
    }
}
