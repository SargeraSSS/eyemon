//! Loading the theme from disk.

use eyemon_core::config::ThemeChoice;
use eyemon_core::theme::Theme;

use crate::paths::{Paths, ThemeLocation};

/// Loads the theme for `choice`. Any problem falls back to ANSI colors: a
/// broken theme must never stop the monitor. The second value says why the
/// fallback happened, for the events panel.
pub fn load(paths: &Paths, choice: &ThemeChoice) -> (Theme, Option<String>) {
    let (path, name) = match paths.resolve_theme(choice) {
        ThemeLocation::Ansi { reason } => {
            tracing::info!(reason, "using ANSI colors");
            // Asking for ANSI is not a problem worth reporting.
            let note =
                (*choice != ThemeChoice::Ansi).then(|| format!("{reason}, using terminal colors"));
            return (Theme::ansi(), note);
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
            Ok(theme) => (theme, None),
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "invalid theme, using ANSI colors");
                (
                    Theme::ansi(),
                    Some(format!("invalid theme {}: {err}", path.display())),
                )
            }
        },
        Err(err) => {
            tracing::warn!(path = %path.display(), %err, "cannot read theme, using ANSI colors");
            (
                Theme::ansi(),
                Some(format!("cannot read theme {}: {err}", path.display())),
            )
        }
    }
}
