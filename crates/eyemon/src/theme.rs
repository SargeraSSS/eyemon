//! Loading the theme from disk.

use eyemon_core::config::ThemeChoice;
use eyemon_core::theme::Theme;

use crate::paths::{Paths, ThemeLocation};

/// Loads the theme for `choice`. Any problem falls back to ANSI colors with a
/// warning in the log: a broken theme must never stop the monitor.
pub fn load(paths: &Paths, choice: &ThemeChoice) -> Theme {
    let (path, name) = match paths.resolve_theme(choice) {
        ThemeLocation::Ansi { reason } => {
            tracing::info!(reason, "using ANSI colors");
            return Theme::ansi();
        }
        ThemeLocation::Omarchy { colors, name } => {
            let name = name.unwrap_or_else(|| "omarchy".to_owned());
            (colors, name)
        }
        ThemeLocation::File(path) => {
            let name = path
                .file_stem()
                .map_or_else(|| "custom".to_owned(), |s| s.to_string_lossy().into_owned());
            (path, name)
        }
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => match Theme::from_omarchy_toml(&name, &text) {
            Ok(theme) => theme,
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "invalid theme, using ANSI colors");
                Theme::ansi()
            }
        },
        Err(err) => {
            tracing::warn!(path = %path.display(), %err, "cannot read theme, using ANSI colors");
            Theme::ansi()
        }
    }
}
