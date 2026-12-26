use std::path::PathBuf;
use std::process::Command;

const PLUGIN: &str = "omarchy/plugins/sargerasss.eyemon";

pub fn window() {
    let Some(shell) = shell_qml() else {
        tracing::warn!("cannot open the window: the ui folder is not installed");
        return;
    };
    let status = Command::new("systemd-run")
        .args([
            "--user",
            "--collect",
            "--quiet",
            "--setenv=QS_APP_ID=eyemon",
        ])
        .args(["qs", "-n", "-p"])
        .arg(shell)
        .status();
    if !status.as_ref().is_ok_and(|s| s.success()) {
        tracing::warn!(?status, "cannot open the window");
    }
}

fn shell_qml() -> Option<PathBuf> {
    let base = |name: &str, fallback: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(fallback)))
    };
    [
        std::env::var_os("EYEMON_UI_DIR").map(PathBuf::from),
        base("XDG_CONFIG_HOME", ".config").map(|dir| dir.join(PLUGIN)),
        base("XDG_DATA_HOME", ".local/share").map(|dir| dir.join("eyemon/ui")),
        Some(PathBuf::from("/usr/share/eyemon/ui")),
    ]
    .into_iter()
    .flatten()
    .map(|dir| dir.join("shell.qml"))
    .find(|file| file.is_file())
}
