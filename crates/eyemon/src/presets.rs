//! Finding presets: user files in `~/.config/eyemon/presets/*.toml` override
//! built-in presets of the same name.

use std::path::Path;

use eyemon_core::preset::{BUILT_IN, Preset};

/// Where a preset came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    BuiltIn,
    File(std::path::PathBuf),
}

/// All presets: built-ins, then user files (a user file replaces a built-in
/// with the same name). Broken files are returned as errors, not skipped silently.
pub fn all(dir: &Path) -> (Vec<(Preset, Origin)>, Vec<String>) {
    let mut presets: Vec<(Preset, Origin)> = BUILT_IN
        .iter()
        .map(|(_, text)| {
            (
                Preset::from_toml_str(text).expect("built-in presets are valid"),
                Origin::BuiltIn,
            )
        })
        .collect();
    let mut errors = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(Result::ok).map(|e| e.path()).collect())
        .unwrap_or_default();
    files.retain(|p| p.extension().is_some_and(|e| e == "toml"));
    files.sort();
    for path in files {
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| Preset::from_toml_str(&text).map_err(|e| e.to_string()));
        match parsed {
            Ok(preset) => {
                presets.retain(|(p, _)| p.name != preset.name);
                presets.push((preset, Origin::File(path)));
            }
            Err(err) => errors.push(format!("{}: {err}", path.display())),
        }
    }
    (presets, errors)
}

/// The preset called `name`, or the default with a reason why.
pub fn load(dir: &Path, name: &str) -> (Preset, Option<String>) {
    let (presets, errors) = all(dir);
    for e in &errors {
        tracing::warn!(error = %e, "invalid preset");
    }
    match presets.into_iter().find(|(p, _)| p.name == name) {
        Some((preset, _)) => (preset, None),
        None => (
            Preset::default_preset(),
            Some(format!("preset `{name}` not found, using balanced")),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_files_override_built_ins_and_errors_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("balanced.toml"),
            "name = \"balanced\"\nkey = 1\n[detect]\nz_enter = 5.0\nz_exit = 2.0\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("mine.toml"), "name = \"mine\"\nkey = 7\n").unwrap();
        std::fs::write(dir.path().join("broken.toml"), "name = ").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "ignored").unwrap();

        let (presets, errors) = all(dir.path());
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("broken.toml"));
        let names: Vec<&str> = presets.iter().map(|(p, _)| p.name.as_str()).collect();
        assert_eq!(names.iter().filter(|n| **n == "balanced").count(), 1);
        assert!(names.contains(&"mine") && names.contains(&"gaming"));

        let (balanced, note) = load(dir.path(), "balanced");
        assert_eq!(balanced.detect.z_enter, 5.0);
        assert!(note.is_none());
        let (fallback, note) = load(dir.path(), "nope");
        assert_eq!(fallback.name, "balanced");
        assert!(note.unwrap().contains("nope"));
    }
}
