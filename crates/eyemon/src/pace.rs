//! Adaptive frame rate: the eye slows down when the machine is busy, so the
//! monitor does not add to the load it is showing (PLAN.md, D13).

use std::time::{Duration, Instant};

/// Busy this long before slowing down.
pub const ENTER_AFTER: Duration = Duration::from_secs(5);
/// Quiet this long before speeding up again.
pub const EXIT_AFTER: Duration = Duration::from_secs(10);
/// Leave eco mode only this far below the threshold.
pub const EXIT_MARGIN: f32 = 10.0;

#[derive(Debug, Clone)]
pub struct Pace {
    pub fps_max: u32,
    pub fps_eco: u32,
    pub threshold: f32,
    eco: bool,
    /// A fullscreen game is running: eco regardless of the CPU.
    game: bool,
    since: Option<Instant>,
}

impl Pace {
    pub fn new(fps_max: u32, fps_eco: u32, threshold: f32) -> Self {
        Pace {
            fps_max,
            fps_eco: fps_eco.min(fps_max),
            threshold,
            eco: false,
            game: false,
            since: None,
        }
    }

    pub fn eco(&self) -> bool {
        self.eco || self.game
    }

    pub fn game(&self) -> bool {
        self.game
    }

    pub fn fps(&self) -> u32 {
        if self.eco() {
            self.fps_eco
        } else {
            self.fps_max
        }
    }

    /// Sets whether a fullscreen game runs; returns true when the frame rate changed.
    pub fn set_game(&mut self, game: bool) -> bool {
        let before = self.fps();
        self.game = game;
        self.fps() != before
    }

    /// Feeds the current total CPU; returns true when the frame rate changed.
    pub fn update(&mut self, cpu: f32, now: Instant) -> bool {
        let pushing = if self.eco {
            cpu < self.threshold - EXIT_MARGIN
        } else {
            cpu > self.threshold
        };
        if !pushing {
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        let need = if self.eco { EXIT_AFTER } else { ENTER_AFTER };
        if now.saturating_duration_since(since) >= need {
            self.eco = !self.eco;
            self.since = None;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(p: &mut Pace, t0: Instant, from: u64, secs: u64, cpu: f32) -> Vec<u64> {
        (from..from + secs)
            .filter(|s| p.update(cpu, t0 + Duration::from_secs(*s)))
            .collect()
    }

    #[test]
    fn a_game_forces_eco_and_releases_it() {
        let mut p = Pace::new(30, 8, 85.0);
        assert!(p.set_game(true));
        assert!(p.eco() && p.game());
        assert_eq!(p.fps(), 8);
        assert!(!p.set_game(true));
        assert!(p.set_game(false));
        assert_eq!(p.fps(), 30);
        // Already in eco from the CPU: the game changes nothing visible.
        let t0 = Instant::now();
        run(&mut p, t0, 0, 6, 95.0);
        assert!(p.eco());
        assert!(!p.set_game(true));
        assert!(!p.set_game(false));
        assert_eq!(p.fps(), 8);
    }

    #[test]
    fn enters_after_five_busy_seconds_and_leaves_after_ten_quiet_ones() {
        let mut p = Pace::new(30, 8, 85.0);
        let t0 = Instant::now();
        assert_eq!(run(&mut p, t0, 0, 4, 95.0), Vec::<u64>::new());
        assert_eq!(run(&mut p, t0, 4, 4, 95.0), vec![5]);
        assert!(p.eco());
        assert_eq!(p.fps(), 8);
        // 80 % is below the threshold but not below the exit margin: stay.
        assert!(run(&mut p, t0, 8, 30, 80.0).is_empty());
        assert_eq!(run(&mut p, t0, 38, 12, 40.0), vec![48]);
        assert_eq!(p.fps(), 30);
    }

    #[test]
    fn a_dip_resets_the_timer() {
        let mut p = Pace::new(30, 8, 85.0);
        let t0 = Instant::now();
        run(&mut p, t0, 0, 4, 95.0);
        run(&mut p, t0, 4, 1, 50.0);
        assert!(run(&mut p, t0, 5, 4, 95.0).is_empty());
        assert!(!p.eco());
    }
}
