//! Shared data model.

use std::fmt;

/// Health level of a metric, a target or the whole system. Ordered from best to worst.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    #[default]
    Calm,
    Alert,
    Critical,
    Down,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::Calm, Level::Alert, Level::Critical, Level::Down];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn label(self) -> &'static str {
        match self {
            Level::Calm => "calm",
            Level::Alert => "alert",
            Level::Critical => "critical",
            Level::Down => "down",
        }
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}
