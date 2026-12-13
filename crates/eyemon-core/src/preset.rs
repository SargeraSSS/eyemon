//! Presets: detection parameters, thresholds, the mood widget and the
//! metric → signal mapping.
//!
//! Built-in presets are compiled in; user presets live in
//! `~/.config/eyemon/presets/*.toml` and use the same schema.

use serde::{Deserialize, Serialize};

use crate::model::{Level, MetricId};

pub const BALANCED: &str = include_str!("../../../presets/balanced.toml");
pub const SENSITIVE: &str = include_str!("../../../presets/sensitive.toml");
pub const CALM: &str = include_str!("../../../presets/calm.toml");
pub const GAMING: &str = include_str!("../../../presets/gaming.toml");

/// Built-in presets as `(file name, text)`.
pub const BUILT_IN: [(&str, &str); 4] = [
    ("balanced", BALANCED),
    ("sensitive", SENSITIVE),
    ("calm", CALM),
    ("gaming", GAMING),
];

#[derive(Debug, thiserror::Error)]
pub enum PresetError {
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error("unknown metric `{0}`")]
    UnknownMetric(String),
    #[error("invalid value for `{key}`: {reason}")]
    Invalid { key: String, reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    pub name: String,
    /// Switch key 1–9.
    #[serde(default)]
    pub key: Option<u8>,
    #[serde(default)]
    pub detect: Detect,
    #[serde(default)]
    pub widget: Widget,
    #[serde(default)]
    pub eye: Eye,
    #[serde(default)]
    pub notify: Notify,
    #[serde(default, rename = "rule")]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub mapping: Mapping,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Detect {
    /// Half-life of the EWMA baseline, seconds.
    pub half_life_s: f32,
    pub z_enter: f32,
    pub z_exit: f32,
    /// How long z must stay above `z_enter` to count as an anomaly.
    pub hold_s: f32,
    /// Floor for σ as a fraction of the metric's natural scale.
    pub min_std_frac: f32,
}

impl Default for Detect {
    fn default() -> Self {
        Detect {
            half_life_s: 120.0,
            z_enter: 3.2,
            z_exit: 1.5,
            hold_s: 10.0,
            min_std_frac: 0.03,
        }
    }
}

/// The mood widget: which skin draws the mood, and how often.
///
/// Frame settings left out here are taken from `[eye]`, where older presets
/// kept them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Widget {
    /// `eye`, `fire`, `bonsai`, …
    pub skin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps_max: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps_eco: Option<u32>,
    /// Above this total CPU the animation slows down to `fps_eco`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eco_cpu_pct: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub half_blocks: Option<bool>,
}

impl Default for Widget {
    fn default() -> Self {
        Widget {
            skin: "eye".into(),
            fps_max: None,
            fps_eco: None,
            eco_cpu_pct: None,
            half_blocks: None,
        }
    }
}

/// Settings of the eye skin. The frame settings are still read here for
/// older presets; `[widget]` wins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Eye {
    pub shader: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps_max: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps_eco: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eco_cpu_pct: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub half_blocks: Option<bool>,
}

impl Default for Eye {
    fn default() -> Self {
        Eye {
            shader: "proto".into(),
            fps_max: None,
            fps_eco: None,
            eco_cpu_pct: None,
            half_blocks: None,
        }
    }
}

/// The frame settings in effect: `[widget]`, then `[eye]`, then defaults.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frames {
    pub fps_max: u32,
    pub fps_eco: u32,
    pub eco_cpu_pct: f32,
    pub half_blocks: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Notify {
    pub enabled: bool,
    pub min_level: NotifyLevel,
    /// Minimum time between two notifications about the same metric.
    pub cooldown_s: u64,
}

impl Default for Notify {
    fn default() -> Self {
        Notify {
            enabled: true,
            min_level: NotifyLevel::Critical,
            cooldown_s: 600,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotifyLevel {
    Alert,
    Critical,
}

impl NotifyLevel {
    pub fn level(self) -> Level {
        match self {
            NotifyLevel::Alert => Level::Alert,
            NotifyLevel::Critical => Level::Critical,
        }
    }
}

/// An absolute threshold. Values are in preset units (rates in MB/s).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub metric: String,
    pub warn: f32,
    pub crit: f32,
    /// How long the value must stay above a threshold before the level rises.
    #[serde(default)]
    pub hold_s: f32,
    /// Leave `alert` only below this value; default `0.95 × warn`.
    #[serde(default)]
    pub clear: Option<f32>,
}

/// Which metric drives which signal. Every skin reads the same signals: the
/// eye shows `load` as its pupil, the fire as the height of its flames.
///
/// The names of older presets still work: `pupil` is `load`, `redness` is
/// `memory`, `iris_spin` is `flow` and `twitch` is `jitter`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mapping {
    #[serde(alias = "pupil")]
    pub load: String,
    #[serde(alias = "redness")]
    pub memory: String,
    #[serde(alias = "iris_spin")]
    pub flow: String,
    #[serde(alias = "twitch")]
    pub jitter: String,
    pub heat: String,
    /// Older presets only: the pulse now follows `load`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pulse: Option<String>,
}

impl Default for Mapping {
    fn default() -> Self {
        Mapping {
            load: "cpu_total".into(),
            memory: "ram_used_pct".into(),
            flow: "net_total_mb_s".into(),
            jitter: "cpu_temp".into(),
            heat: "gpu_temp".into(),
            pulse: None,
        }
    }
}

/// A metric reference in a mapping: a real metric, or the network total.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapSource {
    Metric(MetricId),
    NetTotal,
}

impl MapSource {
    pub fn parse(key: &str) -> Result<Self, PresetError> {
        if key == "net_total_mb_s" {
            return Ok(MapSource::NetTotal);
        }
        MetricId::from_key(key)
            .map(MapSource::Metric)
            .ok_or_else(|| PresetError::UnknownMetric(key.to_owned()))
    }
}

/// A rule with its metric resolved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedRule {
    pub metric: MetricId,
    pub warn: f32,
    pub crit: f32,
    pub hold_s: f32,
    pub clear: f32,
}

/// The mapping with metric names resolved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedMapping {
    pub load: MapSource,
    pub memory: MapSource,
    pub flow: MapSource,
    pub jitter: MapSource,
    pub heat: MapSource,
}

impl Preset {
    pub fn from_toml_str(text: &str) -> Result<Self, PresetError> {
        let preset: Preset = toml::from_str(text)?;
        preset.validate()?;
        Ok(preset)
    }

    pub fn built_in(name: &str) -> Option<Preset> {
        BUILT_IN
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, text)| Preset::from_toml_str(text).expect("built-in presets are valid"))
    }

    pub fn default_preset() -> Preset {
        Preset::built_in("balanced").expect("balanced is built in")
    }

    pub fn validate(&self) -> Result<(), PresetError> {
        let invalid = |key: &str, reason: &str| PresetError::Invalid {
            key: key.into(),
            reason: reason.into(),
        };
        if self.name.trim().is_empty() {
            return Err(invalid("name", "must not be empty"));
        }
        if let Some(k) = self.key
            && !(1..=9).contains(&k)
        {
            return Err(invalid("key", "must be 1–9"));
        }
        let d = &self.detect;
        if d.half_life_s <= 0.0 {
            return Err(invalid("detect.half_life_s", "must be positive"));
        }
        if d.z_exit <= 0.0 || d.z_enter <= d.z_exit {
            return Err(invalid(
                "detect.z_enter",
                "must be greater than z_exit, both positive",
            ));
        }
        if !(0.0..=600.0).contains(&d.hold_s) {
            return Err(invalid("detect.hold_s", "must be 0–600 seconds"));
        }
        if !(0.0..1.0).contains(&d.min_std_frac) {
            return Err(invalid("detect.min_std_frac", "must be in 0..1"));
        }
        let f = self.frames();
        if !(1..=120).contains(&f.fps_max) || !(1..=120).contains(&f.fps_eco) {
            return Err(invalid("widget.fps_max", "fps must be 1–120"));
        }
        if self.widget.skin.trim().is_empty() {
            return Err(invalid("widget.skin", "must not be empty"));
        }
        for rule in &self.rules {
            let metric = MetricId::from_key(&rule.metric)
                .ok_or_else(|| PresetError::UnknownMetric(rule.metric.clone()))?;
            if rule.crit < rule.warn {
                return Err(invalid(
                    &format!("rule {}", metric.key()),
                    "crit must be ≥ warn",
                ));
            }
            if rule.hold_s < 0.0 {
                return Err(invalid(
                    &format!("rule {}", metric.key()),
                    "hold_s must be ≥ 0",
                ));
            }
            if rule.clear.is_some_and(|c| c > rule.warn) {
                return Err(invalid(
                    &format!("rule {}", metric.key()),
                    "clear must be ≤ warn",
                ));
            }
        }
        self.resolved_mapping()?;
        Ok(())
    }

    pub fn resolved_rules(&self) -> Vec<ResolvedRule> {
        self.rules
            .iter()
            .filter_map(|r| {
                Some(ResolvedRule {
                    metric: MetricId::from_key(&r.metric)?,
                    warn: r.warn,
                    crit: r.crit,
                    hold_s: r.hold_s,
                    clear: r.clear.unwrap_or(r.warn * 0.95),
                })
            })
            .collect()
    }

    pub fn resolved_mapping(&self) -> Result<ResolvedMapping, PresetError> {
        let m = &self.mapping;
        if let Some(pulse) = &m.pulse {
            MapSource::parse(pulse)?;
        }
        Ok(ResolvedMapping {
            load: MapSource::parse(&m.load)?,
            memory: MapSource::parse(&m.memory)?,
            flow: MapSource::parse(&m.flow)?,
            jitter: MapSource::parse(&m.jitter)?,
            heat: MapSource::parse(&m.heat)?,
        })
    }

    /// Frame settings: `[widget]` wins over `[eye]`, where older presets kept them.
    pub fn frames(&self) -> Frames {
        let (w, e) = (&self.widget, &self.eye);
        Frames {
            fps_max: w.fps_max.or(e.fps_max).unwrap_or(30),
            fps_eco: w.fps_eco.or(e.fps_eco).unwrap_or(8),
            eco_cpu_pct: w.eco_cpu_pct.or(e.eco_cpu_pct).unwrap_or(85.0),
            half_blocks: w.half_blocks.or(e.half_blocks).unwrap_or(false),
        }
    }

    /// Things in a valid preset that do not work as written any more.
    pub fn notes(&self) -> Vec<String> {
        let m = &self.mapping;
        match &m.pulse {
            Some(pulse) if *pulse != m.load => vec![format!(
                "preset {}: mapping.pulse is gone, the pulse follows load ({}), not {pulse}",
                self.name, m.load
            )],
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_presets_are_valid() {
        for (name, text) in BUILT_IN {
            let p = Preset::from_toml_str(text).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(p.name, name);
            assert!(!p.rules.is_empty());
        }
    }

    #[test]
    fn keys_are_unique() {
        let mut keys: Vec<u8> = BUILT_IN
            .iter()
            .filter_map(|(n, _)| Preset::built_in(n).unwrap().key)
            .collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), BUILT_IN.len());
    }

    #[test]
    fn minimal_preset_gets_defaults() {
        let p = Preset::from_toml_str("name = \"x\"").unwrap();
        assert_eq!(p.detect, Detect::default());
        assert!(p.rules.is_empty());
        assert_eq!(p.resolved_mapping().unwrap().flow, MapSource::NetTotal);
        assert_eq!(p.widget.skin, "eye");
        assert_eq!(p.frames().fps_max, 30);
    }

    #[test]
    fn old_eye_names_still_work() {
        let p = Preset::from_toml_str(
            "name = \"x\"\n[eye]\nshader = \"proto\"\nfps_max = 20\nhalf_blocks = true\n\
             [mapping]\npupil = \"gpu_util\"\npulse = \"gpu_util\"\n\
             redness = \"swap_used_pct\"\niris_spin = \"cpu_total\"\ntwitch = \"gpu_temp\"",
        )
        .unwrap();
        let m = p.resolved_mapping().unwrap();
        assert_eq!(m.load, MapSource::Metric(MetricId::GpuUtil));
        assert_eq!(m.memory, MapSource::Metric(MetricId::SwapPct));
        assert_eq!(m.flow, MapSource::Metric(MetricId::CpuTotal));
        assert_eq!(m.jitter, MapSource::Metric(MetricId::GpuTemp));
        assert_eq!(p.frames().fps_max, 20);
        assert!(p.frames().half_blocks);
        assert!(p.notes().is_empty(), "the same pulse as load");
    }

    #[test]
    fn widget_wins_over_eye_and_a_different_pulse_is_noted() {
        let p = Preset::from_toml_str(
            "name = \"x\"\n[widget]\nskin = \"fire\"\nfps_max = 12\n[eye]\nfps_max = 20\n\
             [mapping]\npulse = \"gpu_temp\"",
        )
        .unwrap();
        assert_eq!(p.widget.skin, "fire");
        assert_eq!(p.frames().fps_max, 12);
        assert_eq!(p.notes().len(), 1);
    }

    #[test]
    fn rejects_bad_presets() {
        let bad = [
            "name = \"x\"\n[[rule]]\nmetric = \"cpu_tmp\"\nwarn = 1\ncrit = 2",
            "name = \"x\"\n[[rule]]\nmetric = \"cpu_temp\"\nwarn = 90\ncrit = 80",
            "name = \"x\"\n[detect]\nz_enter = 1.0\nz_exit = 2.0",
            "name = \"x\"\nkey = 12",
            "name = \"x\"\n[mapping]\npupil = \"nope\"",
            "name = \"x\"\n[mapping]\npulse = \"nope\"",
            "name = \"x\"\n[widget]\nfps_max = 0",
            "name = \"x\"\n[widget]\nskin = \"\"",
            "name = \"x\"\ncolour = \"red\"",
        ];
        for text in bad {
            assert!(Preset::from_toml_str(text).is_err(), "accepted: {text}");
        }
    }

    #[test]
    fn clear_defaults_below_warn() {
        let p = Preset::from_toml_str(
            "name = \"x\"\n[[rule]]\nmetric = \"ram_used_pct\"\nwarn = 80\ncrit = 90",
        )
        .unwrap();
        assert_eq!(p.resolved_rules()[0].clear, 76.0);
    }
}
