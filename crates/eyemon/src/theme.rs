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
            let name = file_theme_name(&path);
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

/// `themes/tokyo-night/colors.toml` is "tokyo-night"; `dusk.toml` is "dusk".
/// Omarchy's current theme (`current/theme/colors.toml`) is named in
/// `current/theme.name`.
fn file_theme_name(path: &std::path::Path) -> String {
    if let Some(name) = path
        .parent()
        .filter(|dir| dir.file_name().is_some_and(|n| n == "theme"))
        .and_then(|dir| dir.parent())
        .and_then(|root| std::fs::read_to_string(root.join("theme.name")).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
    {
        return name;
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    let parent = path
        .parent()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().into_owned());
    match (stem.as_deref(), parent) {
        (Some("colors"), Some(dir)) => dir,
        (Some(stem), _) => stem.to_owned(),
        _ => "custom".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn file_theme_names() {
        assert_eq!(
            file_theme_name(Path::new("/t/tokyo-night/colors.toml")),
            "tokyo-night"
        );
        assert_eq!(file_theme_name(Path::new("/t/dusk.toml")), "dusk");
    }

    #[test]
    fn the_current_omarchy_theme_is_named_by_theme_name() {
        let dir = tempfile::tempdir().unwrap();
        let colors = dir.path().join("current/theme/colors.toml");
        std::fs::create_dir_all(colors.parent().unwrap()).unwrap();
        assert_eq!(file_theme_name(&colors), "theme", "no theme.name yet");
        std::fs::write(dir.path().join("current/theme.name"), "solitude\n").unwrap();
        assert_eq!(file_theme_name(&colors), "solitude");
    }
}
