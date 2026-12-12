//! Prints one reading of every local source: `cargo run -p eyemon-sources --example dump`.
use std::time::Duration;

use eyemon_sources::{Source, gpu, processes, sensors, system, zram};

fn main() {
    let sec = Duration::from_secs(1);
    let mut sources: Vec<Box<dyn Source>> = Vec::new();
    match system::SystemSource::new(sec) {
        Ok(s) => sources.push(Box::new(s)),
        Err(e) => println!("system: {e}"),
    }
    match processes::ProcessSource::new(sec) {
        Ok(s) => sources.push(Box::new(s)),
        Err(e) => println!("processes: {e}"),
    }
    match sensors::SensorSource::new(sensors::HWMON_ROOT, sec) {
        Ok(s) => sources.push(Box::new(s)),
        Err(e) => println!("sensors: {e}"),
    }
    match gpu::GpuSource::new(false, sec) {
        Ok(s) => sources.push(Box::new(s)),
        Err(e) => println!("gpu: {e}"),
    }
    sources.push(Box::new(zram::ZramSource::new(sec)));
    std::thread::sleep(sec);
    for s in &mut sources {
        match s.sample() {
            Ok(eyemon_core::reading::Reading::Processes(p)) => {
                println!(
                    "{}: {} processes, top: {:?}",
                    s.id(),
                    p.len(),
                    p.first().map(|p| (&p.name, p.cpu_pct))
                )
            }
            Ok(r) => println!("{}: {r:#?}", s.id()),
            Err(e) => println!("{}: {e}", s.id()),
        }
    }
}
