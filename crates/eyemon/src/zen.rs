//! Zen mode (M9): a sleepy eye under an aurora that follows the music.
//! Bass widens the pupil and opens the eye, a beat sends a ripple, mids
//! brighten the aurora, highs light the stars. A real alert still wins: the
//! eye then shows the monitored state, as everywhere else.

use eyemon_core::model::Level;
use eyemon_core::mood::{Gaze, Mood, MoodTarget};
use eyemon_core::signals::Music;
use eyemon_sources::audio::{AudioFrame, BARS};

/// Ripples fade out over this many seconds.
pub const RIPPLE_S: f64 = 2.6;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ripple {
    pub born: f64,
    pub strength: f32,
}

/// The smoothed sound and the ripples on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub bass: f32,
    pub mid: f32,
    pub high: f32,
    /// 1 on a beat, decays within a third of a second.
    pub kick: f32,
    pub ripples: Vec<Ripple>,
    pub spectrum: Vec<f32>,
    /// What the caption says: the source or why there is no sound.
    pub source: String,
    pub silent_reason: Option<String>,
    beats: u64,
}

impl Default for Scene {
    fn default() -> Self {
        Scene {
            bass: 0.0,
            mid: 0.0,
            high: 0.0,
            kick: 0.0,
            ripples: Vec::new(),
            spectrum: vec![0.0; BARS],
            source: String::new(),
            silent_reason: None,
            beats: 0,
        }
    }
}

fn ease(v: &mut f32, to: f32, rate: f32, dt: f32) {
    *v += (to - *v) * (rate * dt).min(1.0);
}

impl Scene {
    /// Follows `frame` (or silence) over `dt` seconds at time `t`.
    pub fn update(&mut self, frame: Option<&AudioFrame>, t: f64, dt: f32) {
        let quiet = AudioFrame::default();
        let f = frame.unwrap_or(&quiet);
        // Fast attack, slow release, as in the prototype.
        let rate = |to: f32, now: f32, up: f32, down: f32| if to > now { up } else { down };
        let r = rate(f.bass, self.bass, 30.0, 6.0);
        ease(&mut self.bass, f.bass, r, dt);
        ease(&mut self.mid, f.mid, 5.0, dt);
        let r = rate(f.high, self.high, 25.0, 4.0);
        ease(&mut self.high, f.high, r, dt);
        // A new capture counts from zero again: only growth is a beat.
        if f.beats > self.beats {
            self.kick = 1.0;
            self.ripples.push(Ripple {
                born: t,
                strength: 0.45 + f.beat * 0.7,
            });
        }
        self.beats = f.beats;
        self.kick = (self.kick - dt * 3.2).max(0.0);
        self.ripples.retain(|r| t - r.born < RIPPLE_S);
        self.spectrum.resize(BARS, 0.0);
        for (s, v) in self
            .spectrum
            .iter_mut()
            .zip(f.spectrum.iter().chain(std::iter::repeat(&0.0)))
        {
            if *v > *s {
                *s = *v;
            } else {
                ease(s, *v, 7.0, dt);
            }
        }
        self.source = f.source.clone();
        self.silent_reason = f.error.clone();
    }

    /// The smoothed sound, for the skins.
    pub fn music(&self) -> Music {
        Music {
            bass: self.bass,
            mid: self.mid,
            high: self.high,
            kick: self.kick,
        }
    }
}

/// The sleepy eye's targets; a real alert keeps `monitored`.
pub fn sleepy(monitored: &MoodTarget, music: &Music, t: f64) -> MoodTarget {
    if monitored.level >= Level::Alert {
        return *monitored;
    }
    let breath = 0.5 + 0.5 * (t * 0.55).sin() as f32;
    MoodTarget {
        pupil: 0.12 + 0.05 * music.bass,
        pulse_hz: 0.4,
        spin_speed: 0.12 + 0.9 * music.mid,
        twitch: 0.0,
        tears: 0.0,
        stress: 0.0,
        openness: 0.5 + 0.08 * breath + 0.3 * music.bass,
        gaze: Gaze::Wander,
        ..*monitored
    }
}

/// The pupil follows a beat at once; the mood alone would smooth it away.
/// `pupil_scale` narrows the pupil, e.g. when the cursor is over the eye.
pub fn follow_beat(
    mood: &mut Mood,
    monitored: &MoodTarget,
    music: &Music,
    dt: f32,
    pupil_scale: f32,
) {
    if monitored.level >= Level::Alert {
        return;
    }
    let to = (0.12 + 0.1 * music.kick + 0.05 * music.bass) * pupil_scale;
    ease(&mut mood.pupil, to, 10.0, dt);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(bass: f32, beats: u64) -> AudioFrame {
        AudioFrame {
            bass,
            beats,
            beat: bass,
            spectrum: vec![bass; BARS],
            ..AudioFrame::default()
        }
    }

    #[test]
    fn a_beat_makes_a_ripple_that_fades() {
        let mut s = Scene::default();
        s.update(Some(&frame(0.1, 0)), 0.0, 0.03);
        assert!(s.ripples.is_empty());
        s.update(Some(&frame(0.9, 1)), 0.1, 0.03);
        assert_eq!(s.ripples.len(), 1);
        assert!(s.kick > 0.9);
        // The same beat count again is not a new beat.
        s.update(Some(&frame(0.9, 1)), 0.2, 0.03);
        assert_eq!(s.ripples.len(), 1);
        s.update(Some(&frame(0.9, 2)), 0.5, 0.03);
        assert_eq!(s.ripples.len(), 2);
        s.update(None, 4.0, 0.03);
        assert!(s.ripples.is_empty());
        assert!(s.kick < 0.9);
    }

    #[test]
    fn music_opens_the_eye_but_an_alert_wins() {
        let mut s = Scene::default();
        let calm = MoodTarget::default();
        let quiet = sleepy(&calm, &s.music(), 0.0);
        for i in 0..30 {
            s.update(Some(&frame(1.0, 0)), f64::from(i) * 0.03, 0.03);
        }
        let loud = sleepy(&calm, &s.music(), 0.0);
        assert!(loud.openness > quiet.openness + 0.2);
        assert!(loud.pupil > quiet.pupil);
        let alert = MoodTarget::from_basics(0.95, 0.5, 0.0, Level::Critical);
        assert_eq!(sleepy(&alert, &s.music(), 0.0), alert);
    }
}
