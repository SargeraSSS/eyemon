//! `eyemon history`: what happened around a moment, from the SQLite history.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Local, NaiveDate, NaiveTime, TimeZone};
use eyemon_core::detect::fmt_value;
use eyemon_core::model::MetricId;
use eyemon_core::target::fmt_ms;

use crate::history::{LATENCY_MS, LOCAL, Point, Store, StoredEvent, UP};
use crate::tui::widgets::sparkline;

/// Columns of the little charts.
const CHART: usize = 40;

/// `now`, `-90m`, `-3h`, `-2d`, `03:00`, `yesterday 03:00`, `2026-12-11 03:00`.
/// A bare time in the future means yesterday.
pub fn parse_at(s: &str, now: DateTime<Local>) -> Result<DateTime<Local>> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("now") {
        return Ok(now);
    }
    if let Some(ago) = s.strip_prefix('-') {
        return Ok(now - parse_span(ago)?);
    }
    let local = |date: NaiveDate, time: NaiveTime| -> Result<DateTime<Local>> {
        Local
            .from_local_datetime(&date.and_time(time))
            .earliest()
            .context("that time does not exist here (a DST jump)")
    };
    let time = |t: &str| {
        NaiveTime::parse_from_str(t, "%H:%M")
            .or_else(|_| NaiveTime::parse_from_str(t, "%H:%M:%S"))
            .with_context(|| format!("`{t}` is not a time like 03:00"))
    };
    if let Some(t) = s.strip_prefix("yesterday") {
        return local(now.date_naive() - Duration::days(1), time(t.trim())?);
    }
    if let Some(t) = s.strip_prefix("today") {
        return local(now.date_naive(), time(t.trim())?);
    }
    if let Some((d, t)) = s.split_once([' ', 'T']) {
        let date = NaiveDate::parse_from_str(d, "%Y-%m-%d")
            .with_context(|| format!("`{d}` is not a date like 2026-12-11"))?;
        return local(date, time(t)?);
    }
    let at = local(now.date_naive(), time(s)?)?;
    Ok(if at > now { at - Duration::days(1) } else { at })
}

/// `90m`, `2h`, `1d`, `30s`.
pub fn parse_span(s: &str) -> Result<Duration> {
    let s = s.trim();
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let n: i64 = num
        .parse()
        .with_context(|| format!("`{s}` is not a span like 90m, 2h or 1d"))?;
    Ok(match unit {
        "s" => Duration::seconds(n),
        "m" | "min" => Duration::minutes(n),
        "h" => Duration::hours(n),
        "d" => Duration::days(n),
        _ => bail!("`{s}` is not a span like 90m, 2h or 1d"),
    })
}

/// A value as people read it.
fn show(metric: &str, v: f64) -> String {
    match MetricId::from_key(metric) {
        Some(m) => fmt_value(m, v as f32),
        None if metric == LATENCY_MS => fmt_ms(v as f32),
        None if metric == UP => format!("{:.0}%", v * 100.0),
        None => format!("{v:.1}"),
    }
}

fn label(metric: &str) -> String {
    match MetricId::from_key(metric) {
        Some(m) => m.label().to_owned(),
        None if metric == LATENCY_MS => "latency".to_owned(),
        None => metric.to_owned(),
    }
}

/// The chart scale of a metric: its natural scale, or the largest value seen.
fn scale(metric: &str, points: &[&Point]) -> f32 {
    let seen = points.iter().map(|p| p.max).fold(0.0, f64::max) as f32;
    match MetricId::from_key(metric) {
        Some(m) if !m.is_rate() => m.scale(),
        _ if metric == UP => 1.0,
        _ => seen.max(f32::EPSILON),
    }
}

/// The report for `[from, to)`.
pub fn render(
    store: &Store,
    from: DateTime<Local>,
    to: DateTime<Local>,
    host: &str,
) -> Result<String> {
    let (f, t) = (from.timestamp(), to.timestamp());
    let points = store.points(f, t)?;
    let events = store.events(f, t)?;
    let same_day = from.date_naive() == (to - Duration::seconds(1)).date_naive();
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} – {}",
        from.format("%Y-%m-%d %H:%M"),
        if same_day {
            to.format("%H:%M").to_string()
        } else {
            to.format("%Y-%m-%d %H:%M").to_string()
        }
    );
    if points.is_empty() && events.is_empty() {
        let since = store
            .first_minute()?
            .and_then(|m| Local.timestamp_opt(m, 0).single())
            .map_or("nothing is recorded yet".to_owned(), |d| {
                format!("history starts at {}", d.format("%Y-%m-%d %H:%M"))
            });
        let _ = writeln!(out, "\nnothing recorded in this window ({since}).");
        return Ok(out);
    }

    // target → metric → points
    let mut by: BTreeMap<&str, BTreeMap<&str, Vec<&Point>>> = BTreeMap::new();
    for p in &points {
        by.entry(&p.target)
            .or_default()
            .entry(&p.metric)
            .or_default()
            .push(p);
    }
    let span = (t - f).max(60);
    for (target, metrics) in &by {
        let title = if *target == LOCAL {
            format!("{host} (this machine)")
        } else {
            (*target).to_owned()
        };
        let _ = writeln!(
            out,
            "\n{title:<26} {:>10} {:>10} {:>10}",
            "min", "avg", "max"
        );
        // The dashboard's order, then extras (up, latency).
        let rank = |m: &str| {
            MetricId::from_key(m)
                .and_then(|id| MetricId::ALL.iter().position(|x| *x == id))
                .unwrap_or(usize::MAX)
        };
        let mut metrics: Vec<_> = metrics.iter().collect();
        metrics.sort_by_key(|(m, _)| (rank(m), **m));
        for (metric, pts) in metrics {
            let min = pts.iter().map(|p| p.avg).fold(f64::INFINITY, f64::min);
            let max = pts.iter().map(|p| p.max).fold(f64::NEG_INFINITY, f64::max);
            let avg = pts.iter().map(|p| p.avg).sum::<f64>() / pts.len() as f64;
            // The worst value in each column of the chart.
            let mut cols = vec![f32::NAN; CHART];
            let col = |t: i64| ((t - f) * CHART as i64 / span).clamp(0, CHART as i64 - 1) as usize;
            for p in pts {
                // A minute covers every column it overlaps.
                let (a, b) = (col(p.minute), col(p.minute + 59));
                for c in &mut cols[a..=b.max(a)] {
                    *c = if c.is_nan() {
                        p.max as f32
                    } else {
                        c.max(p.max as f32)
                    };
                }
            }
            let chart: String = sparkline(
                &cols
                    .iter()
                    .map(|v| if v.is_nan() { 0.0 } else { *v })
                    .collect::<Vec<_>>(),
                CHART,
                scale(metric, pts),
            )
            .chars()
            .zip(&cols)
            .map(|(ch, v)| if v.is_nan() { ' ' } else { ch })
            .collect();
            let _ = writeln!(
                out,
                "  {:<24} {:>10} {:>10} {:>10}  {chart}",
                label(metric),
                show(metric, min),
                show(metric, avg),
                show(metric, max),
            );
        }
    }

    let _ = writeln!(out, "\nevents ({})", events.len());
    if events.is_empty() {
        let _ = writeln!(out, "  none");
    }
    for e in &events {
        let _ = writeln!(out, "  {}", event_line(e, same_day));
    }
    Ok(out)
}

fn event_line(e: &StoredEvent, same_day: bool) -> String {
    let at = Local
        .timestamp_millis_opt(e.at_ms)
        .single()
        .map(|d| {
            if same_day {
                d.format("%H:%M:%S").to_string()
            } else {
                d.format("%m-%d %H:%M:%S").to_string()
            }
        })
        .unwrap_or_default();
    format!("{at}  {:<5} {:<20} {}", e.severity, e.subject, e.text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eyemon_core::model::{Event, Severity};

    fn now() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 12, 10, 30, 0).unwrap()
    }

    #[test]
    fn parses_moments() {
        let n = now();
        assert_eq!(parse_at("now", n).unwrap(), n);
        assert_eq!(parse_at("-90m", n).unwrap(), n - Duration::minutes(90));
        assert_eq!(
            parse_at("03:00", n).unwrap(),
            Local.with_ymd_and_hms(2026, 12, 12, 3, 0, 0).unwrap()
        );
        // A bare time later than now is yesterday's.
        assert_eq!(
            parse_at("23:15", n).unwrap(),
            Local.with_ymd_and_hms(2026, 12, 11, 23, 15, 0).unwrap()
        );
        assert_eq!(
            parse_at("yesterday 03:00", n).unwrap(),
            Local.with_ymd_and_hms(2026, 12, 11, 3, 0, 0).unwrap()
        );
        assert_eq!(
            parse_at("2026-12-01 14:05", n).unwrap(),
            Local.with_ymd_and_hms(2026, 12, 1, 14, 5, 0).unwrap()
        );
        assert!(parse_at("tomorrow", n).is_err());
        assert!(parse_at("25:00", n).is_err());
        assert_eq!(parse_span("2h").unwrap(), Duration::hours(2));
        assert!(parse_span("2x").is_err());
    }

    #[test]
    fn report_shows_metrics_targets_and_events() {
        let mut s = Store::in_memory().unwrap();
        let from = Local.with_ymd_and_hms(2026, 12, 11, 2, 0, 0).unwrap();
        let to = from + Duration::hours(2);
        let mut points = Vec::new();
        for i in 0..120 {
            let minute = from.timestamp() + i * 60;
            let temp = if (40..50).contains(&i) { 97.0 } else { 60.0 };
            points.push(Point {
                minute,
                target: String::new(),
                metric: "cpu_temp".into(),
                avg: temp,
                max: temp + 1.0,
            });
            points.push(Point {
                minute,
                target: "vps".into(),
                metric: "up".into(),
                avg: if i < 100 { 1.0 } else { 0.0 },
                max: if i < 100 { 1.0 } else { 0.0 },
            });
        }
        s.write_points(&points).unwrap();
        let mut e = Event::note(
            Severity::Error,
            "cpu_temp",
            "97.0°C ≥ 95°C for 20s → critical",
        );
        e.at = std::time::UNIX_EPOCH
            + std::time::Duration::from_secs((from.timestamp() + 41 * 60) as u64);
        s.write_events(&[e]).unwrap();

        let text = render(&s, from, to, "laptop").unwrap();
        assert!(text.starts_with("2026-12-11 02:00 – 04:00"), "{text}");
        assert!(text.contains("laptop (this machine)"), "{text}");
        assert!(text.contains("CPU temp"), "{text}");
        assert!(text.contains("98.0°C"), "{text}");
        assert!(text.contains("vps"), "{text}");
        assert!(text.contains("83%"), "uptime of vps: {text}");
        assert!(text.contains("02:41:00  ERROR cpu_temp"), "{text}");

        let empty = render(&s, to + Duration::days(1), to + Duration::days(2), "laptop").unwrap();
        assert!(
            empty.contains("history starts at 2026-12-11 02:00"),
            "{empty}"
        );
    }
}
