//! The event journal: one line per event in `events-YYYY-MM-DD.log` (local date).
//! Old files are removed by the log retention in `logs.rs`.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate};
use eyemon_core::model::Event;

pub struct Journal {
    dir: PathBuf,
    open: Option<(NaiveDate, File)>,
}

impl Journal {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Journal {
            dir: dir.into(),
            open: None,
        }
    }

    pub fn path_for(dir: &Path, date: NaiveDate) -> PathBuf {
        dir.join(format!("events-{}.log", date.format("%Y-%m-%d")))
    }

    /// Appends one event, switching files at local midnight.
    pub fn write(&mut self, event: &Event) -> io::Result<()> {
        let at: DateTime<Local> = event.at.into();
        let date = at.date_naive();
        if self.open.as_ref().is_none_or(|(d, _)| *d != date) {
            std::fs::create_dir_all(&self.dir)?;
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(Self::path_for(&self.dir, date))?;
            self.open = Some((date, file));
        }
        let (_, file) = self.open.as_mut().expect("opened above");
        writeln!(file, "{}", line(event, at))
    }
}

/// `2026-12-12T23:03:05+02:00 WARN  cpu_temp  91.0°C ≥ 90°C for 20s → alert`
pub fn line(event: &Event, at: DateTime<Local>) -> String {
    format!(
        "{} {:<5} {:<14} {}",
        at.format("%Y-%m-%dT%H:%M:%S%:z"),
        event.severity.label(),
        event.subject,
        event.text
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use eyemon_core::model::Severity;

    #[test]
    fn appends_lines_to_the_file_of_the_day() {
        let dir = tempfile::tempdir().unwrap();
        let mut j = Journal::new(dir.path());
        let e = Event::note(Severity::Warn, "cpu_temp", "91.0°C → alert");
        j.write(&e).unwrap();
        j.write(&Event::note(Severity::Info, "cpu_temp", "84.0°C → calm"))
            .unwrap();

        let date = DateTime::<Local>::from(e.at).date_naive();
        let text = std::fs::read_to_string(Journal::path_for(dir.path(), date)).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(
            lines[0].contains(" WARN  cpu_temp       91.0°C → alert"),
            "{}",
            lines[0]
        );
        assert!(lines[1].contains(" INFO "));
    }
}
