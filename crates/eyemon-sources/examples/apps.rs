use std::time::Duration;

use eyemon_core::apps::Ranking;
use eyemon_core::reading::Reading;
use eyemon_sources::Source;
use eyemon_sources::apps::Scanner;
use eyemon_sources::processes::ProcessSource;

fn main() {
    let mut source = ProcessSource::new(Duration::from_secs(1)).expect("processes");
    std::thread::sleep(Duration::from_secs(1));
    let Ok(Reading::Processes(procs)) = source.sample() else {
        return;
    };
    let mut apps = Scanner::default().scan(&procs, &[], 1);
    Ranking::default().sort(&mut apps);
    for a in apps {
        println!(
            "{:<28} {:<20} {:<9} {:>6.1}% {:>6} MB {:>4}  {}",
            a.id,
            a.name,
            format!("{:?}", a.kind),
            a.cpu_pct,
            a.mem_bytes / 1_000_000,
            a.procs,
            a.members
                .iter()
                .map(|m| m.name())
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
}
