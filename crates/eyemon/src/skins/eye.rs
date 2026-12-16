//! The eye: the first skin. Its mood ([`Mood`]) eases towards targets read
//! from the signals, and a pluggable [`EyeShader`] draws it (`[eye] shader`).

use eyemon_core::model::Level;
use eyemon_core::mood::{Gaze, Mood, MoodTarget, Motion};
use eyemon_core::preset::ResolvedMapping;
use eyemon_core::signals::Signals;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::{MoodWidget, RenderCtx, SkinEnv, source_label};
use crate::cursor::{EyeSpot, Look, NOTICED_PUPIL};
use crate::eye::{self, EyeShader, EyeView};

pub struct EyeSkin {
    shader: Box<dyn EyeShader>,
    mood: Mood,
    motion: Motion,
    /// Seconds since the skin was made: blinking and idle gaze run on it.
    t: f64,
    look: Option<Look>,
    notes: Vec<String>,
}

impl EyeSkin {
    pub fn new(env: &SkinEnv) -> Self {
        let (shader, note) = eye::shader(&env.shader);
        tracing::debug!(shader = shader.name(), "eye skin");
        EyeSkin {
            shader,
            mood: Mood::new(env.seed),
            motion: Motion {
                calm: env.calm_motion,
            },
            t: 0.0,
            look: None,
            notes: note.into_iter().collect(),
        }
    }
}

impl MoodWidget for EyeSkin {
    fn name(&self) -> &'static str {
        "eye"
    }

    fn legend(&self, map: &ResolvedMapping) -> String {
        format!(
            "pupil {} · vessels {} · iris {}",
            source_label(map.load),
            source_label(map.memory),
            source_label(map.flow)
        )
    }

    fn update(&mut self, signals: &Signals, dt: f32) {
        self.t += f64::from(dt);
        let monitored = MoodTarget::from_signals(signals);
        match &signals.music {
            Some(music) => {
                let mut zen = crate::zen::sleepy(&monitored, music, self.t);
                let noticed = look_at_cursor(&mut zen, self.look);
                self.mood.step(&zen, dt, self.t, self.motion);
                let scale = if noticed { NOTICED_PUPIL } else { 1.0 };
                crate::zen::follow_beat(&mut self.mood, &monitored, music, dt, scale);
            }
            None => {
                let mut target = monitored;
                look_at_cursor(&mut target, self.look);
                self.mood.step(&target, dt, self.t, self.motion);
            }
        }
    }

    fn render(&mut self, buf: &mut Buffer, area: Rect, ctx: &RenderCtx<'_>) {
        let view = EyeView {
            mood: &self.mood,
            theme: ctx.theme,
            aspect: ctx.aspect,
            t: ctx.t,
            half_blocks: ctx.half_blocks,
        };
        eye::render(buf, area, self.shader.as_mut(), &view);
    }

    fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    fn follows_cursor(&self) -> bool {
        true
    }

    fn look(&mut self, look: Option<Look>) {
        self.look = look;
    }

    fn spot(&self, area: Rect, aspect: f32) -> Option<EyeSpot> {
        Some(crate::tui::eye_spot(area, aspect))
    }
}

/// Turns a calm eye towards the cursor; returns whether the cursor is over it.
fn look_at_cursor(target: &mut MoodTarget, look: Option<Look>) -> bool {
    match look {
        Some(l) if target.level < Level::Alert => {
            target.gaze = Gaze::At { x: l.x, y: l.y };
            if l.over {
                target.pupil *= NOTICED_PUPIL;
            }
            l.over
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cursor_moves_a_calm_eye_but_never_an_alarmed_one() {
        let look = Some(Look {
            x: 0.3,
            y: -0.1,
            over: true,
        });
        let mut calm = MoodTarget::default();
        let pupil = calm.pupil;
        assert!(look_at_cursor(&mut calm, look));
        assert_eq!(calm.gaze, Gaze::At { x: 0.3, y: -0.1 });
        assert_eq!(calm.pupil, pupil * NOTICED_PUPIL);

        let alert = MoodTarget::from_basics(0.9, 0.5, 0.0, Level::Critical);
        let mut t = alert;
        assert!(!look_at_cursor(&mut t, look));
        assert_eq!(t, alert);
        // No recent movement: nothing changes.
        let mut calm = MoodTarget::default();
        assert!(!look_at_cursor(&mut calm, None));
        assert_eq!(calm, MoodTarget::default());
    }

    #[test]
    fn an_unknown_shader_is_a_note() {
        let env = SkinEnv {
            shader: "nope".into(),
            ..super::super::tests::env()
        };
        let (skin, notes) = super::super::skin("eye", &env);
        assert_eq!(skin.name(), "eye");
        assert!(notes[0].contains("unknown eye shader `nope`"), "{notes:?}");
    }

    #[test]
    fn down_closes_the_eye() {
        let mut skin = EyeSkin::new(&super::super::tests::env());
        let s = Signals {
            level: Level::Down,
            ..Signals::default()
        };
        for _ in 0..90 {
            skin.update(&s, 1.0 / 30.0);
        }
        assert!(skin.mood.open_eff < 0.01, "{}", skin.mood.open_eff);
    }
}
