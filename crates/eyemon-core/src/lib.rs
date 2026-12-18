//! Pure logic of eyemon: data models, spike detection, mood mapping,
//! presets and theme handling. No IO and no terminal access live here,
//! so everything in this crate is easy to unit test.

pub mod apps;
pub mod color;
pub mod config;
pub mod detect;
pub mod flight;
pub mod health;
pub mod insight;
pub mod model;
pub mod mood;
pub mod preset;
pub mod procs;
pub mod reading;
pub mod signals;
pub mod state;
pub mod target;
pub mod theme;
