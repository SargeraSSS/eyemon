//! Where eyemon keeps its files (XDG) and where it finds the Omarchy theme.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use directories::{BaseDirs, ProjectDirs};
use eyemon_core::config::ThemeChoice;

#[derive(Debug, Clone)]
pub struct Paths {
    /// `~/.config/eyemon/config.toml`
    pub config_file: PathBuf,
    /// `~/.config/eyemon/presets`
    pub presets_dir: PathBuf,
    /// `~/.local/state/eyemon`: event log and technical log.
    pub state_dir: PathBuf,
    /// Omarchy keeps the current theme under these roots, newest location first.
    omarchy_roots: Vec<PathBuf>,
}

impl Paths {
    pub fn discover() -> Result<Self> {
        let project =
            ProjectDirs::from("", "", "eyemon").context("cannot determine the home directory")?;
        let base = BaseDirs::new().context("cannot determine the home directory")?;
        let state_dir = project
            .state_dir()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| project.data_local_dir().to_path_buf());

        let mut omarchy_roots = Vec::new();
        if let Some(state) = base.state_dir() {
            omarchy_roots.push(state.join("omarchy/current"));
        }
        // Older Omarchy versions kept the current theme in the config dir.
        omarchy_roots.push(base.config_dir().join("omarchy/current"));

        Ok(Self {
            config_file: project.config_dir().join("config.toml"),
            presets_dir: project.config_dir().join("presets"),
            state_dir,
            omarchy_roots,
        })
    }

    /// Resolves the theme choice to a concrete source.
    pub fn resolve_theme(&self, choice: &ThemeChoice) -> ThemeLocation {
        match choice {
            ThemeChoice::Ansi => ThemeLocation::Ansi {
                reason: "theme = \"ansi\"",
            },
            ThemeChoice::File(path) => ThemeLocation::File(path.clone()),
            ThemeChoice::Auto => {
                find_omarchy_theme(&self.omarchy_roots).unwrap_or(ThemeLocation::Ansi {
                    reason: "no Omarchy theme found",
                })
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeLocation {
    Omarchy {
        colors: PathBuf,
        name: Option<String>,
    },
    File(PathBuf),
    Ansi {
        reason: &'static str,
    },
}

/// Returns the first root that has `theme/colors.toml`, with the theme name if known.
fn find_omarchy_theme(roots: &[PathBuf]) -> Option<ThemeLocation> {
    roots.iter().find_map(|root| {
        let colors = root.join("theme/colors.toml");
        colors.is_file().then(|| {
            let name = std::fs::read_to_string(root.join("theme.name"))
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            ThemeLocation::Omarchy { colors, name }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn make_theme(root: &Path, name: Option<&str>) {
        fs::create_dir_all(root.join("theme")).unwrap();
        fs::write(root.join("theme/colors.toml"), "accent = \"#ffffff\"\n").unwrap();
        if let Some(name) = name {
            fs::write(root.join("theme.name"), format!("{name}\n")).unwrap();
        }
    }

    #[test]
    fn prefers_the_first_existing_root() {
        let dir = tempfile::tempdir().unwrap();
        let new = dir.path().join("state/omarchy/current");
        let old = dir.path().join("config/omarchy/current");
        make_theme(&old, Some("old"));
        make_theme(&new, Some("solitude"));

        let found = find_omarchy_theme(&[new.clone(), old]).unwrap();
        assert_eq!(
            found,
            ThemeLocation::Omarchy {
                colors: new.join("theme/colors.toml"),
                name: Some("solitude".into())
            }
        );
    }

    #[test]
    fn falls_back_to_the_legacy_root() {
        let dir = tempfile::tempdir().unwrap();
        let new = dir.path().join("state/omarchy/current");
        let old = dir.path().join("config/omarchy/current");
        make_theme(&old, None);

        let found = find_omarchy_theme(&[new, old.clone()]).unwrap();
        assert_eq!(
            found,
            ThemeLocation::Omarchy {
                colors: old.join("theme/colors.toml"),
                name: None
            }
        );
    }

    #[test]
    fn nothing_found() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(find_omarchy_theme(&[dir.path().join("missing")]), None);
    }
}
