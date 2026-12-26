use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use anyhow::Result;
use eyemon_core::model::MetricId;
use serde_json::{Value, json};

use super::Hub;
use crate::history::{LATENCY_MS, LOCAL};

const MAX_POINTS: f64 = 2000.0;
const DEFAULT_POINTS: f64 = 240.0;
const LONGEST_MS: i64 = 400 * 24 * 3600 * 1000;
const MINUTE_MS: i64 = 60_000;
const USUAL_FOR: Duration = Duration::from_secs(3600);

type Point = (i64, f64, f64);

pub fn history(
    hub: &Hub,
    metric: &str,
    from: f64,
    to: f64,
    points: Option<f64>,
    now: i64,
) -> Result<Value> {
    let from = (from as i64).clamp(now - LONGEST_MS, now + 1);
    let to = (to as i64).clamp(from, now + 1);
    let points = points.unwrap_or(DEFAULT_POINTS).clamp(1.0, MAX_POINTS) as i64;
    let bucket = ((to - from).max(1) as u64)
        .div_ceil(points as u64)
        .max(1000) as i64;
    if metric == "cpu_cores" {
        let points = hub.ring().cores(from, to, bucket);
        return Ok(json!({"points": points, "band": null}));
    }
    if from >= to {
        return Ok(json!({"points": [], "band": null}));
    }
    let known = MetricId::from_key(metric);
    let (target, key) = match (metric.strip_prefix("target:"), known) {
        (Some(target), _) => (target, LATENCY_MS),
        (None, Some(_)) => (LOCAL, metric),
        (None, None) => return Ok(json!({"points": [], "band": null})),
    };
    let (seconds, start) = {
        let ring = hub.ring();
        let seconds = match known {
            Some(metric) => ring.metric(metric, from, to),
            None => ring.latency(target, from, to),
        };
        (seconds, ring.start().unwrap_or(now))
    };
    let minutes = if from < start {
        let until = to.min(start - MINUTE_MS);
        let first = (from + MINUTE_MS - 1).div_euclid(MINUTE_MS) * 60;
        hub.store().series(
            target,
            key,
            first,
            until.div_euclid(1000) + 1,
            bucket / 1000,
        )?
    } else {
        Vec::new()
    };
    let points = merge(from, bucket, &minutes, &seconds);
    let band = match known {
        Some(metric) => usual(hub, metric, now)?,
        None => None,
    };
    Ok(json!({"points": points, "band": band}))
}

fn merge(from: i64, bucket: i64, minutes: &[Point], seconds: &[(i64, f64)]) -> Vec<Point> {
    let mut buckets: BTreeMap<i64, (f64, u32, f64)> = BTreeMap::new();
    let minutes = minutes
        .iter()
        .map(|(at, mean, max)| ((at * 1000).max(from), *mean, *max));
    for (at, mean, max) in minutes.chain(seconds.iter().map(|(at, v)| (*at, *v, *v))) {
        let b = buckets.entry((at - from) / bucket).or_insert((0.0, 0, max));
        *b = (b.0 + mean, b.1 + 1, b.2.max(max));
    }
    let short = |v: f64| (v * 100.0).round() / 100.0;
    buckets
        .into_iter()
        .map(|(i, (sum, n, max))| (from + i * bucket, short(sum / f64::from(n)), short(max)))
        .collect()
}

fn usual(hub: &Hub, metric: MetricId, now: i64) -> Result<Option<[f64; 2]>> {
    if let Some((at, band)) = hub.usual().get(&metric)
        && at.elapsed() < USUAL_FOR
    {
        return Ok(*band);
    }
    let band = hub.store().usual(metric.key(), now / 1000)?;
    hub.usual().insert(metric, (Instant::now(), band));
    Ok(band)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Point as Stored;

    #[test]
    fn seconds_and_minutes_are_joined() {
        let minutes = [(60, 10.0, 20.0), (120, 30.0, 90.0)];
        let seconds = [(181_000, 5.0), (182_000, 7.0)];
        assert_eq!(
            merge(60_000, 60_000, &minutes, &seconds),
            [
                (60_000, 10.0, 20.0),
                (120_000, 30.0, 90.0),
                (180_000, 6.0, 7.0)
            ]
        );
        assert_eq!(merge(0, 1_000_000, &minutes, &seconds), [(0, 13.0, 90.0)]);
    }

    #[test]
    fn a_day_comes_from_the_database_and_odd_questions_get_nothing() {
        let hub = Hub::new("test", false, crate::history::Store::in_memory().unwrap());
        let now = 1_000_000 * 60_000;
        let points: Vec<Stored> = (1..=1440)
            .map(|i| Stored {
                minute: now / 1000 - i * 60,
                target: if i % 2 == 0 { "" } else { "api" }.into(),
                metric: if i % 2 == 0 { "cpu_total" } else { LATENCY_MS }.into(),
                avg: 50.0,
                max: 80.0,
            })
            .collect();
        hub.store().write_points(&points).unwrap();
        let day = 86_400_000.0;
        let ask = |metric: &str, from: f64, to: f64, n| {
            history(&hub, metric, from, to, n, now).unwrap()["points"]
                .as_array()
                .unwrap()
                .clone()
        };
        let at = now as f64;
        for metric in ["cpu_total", "target:api"] {
            let points = ask(metric, at - day, at, Some(24.0));
            assert!((24..=25).contains(&points.len()), "{}", points.len());
            assert!(points.iter().all(|p| p[1] == 50.0 && p[2] == 80.0));
        }
        for metric in ["target:nobody", "nonsense", "cpu_cores", "gpu_temp"] {
            assert!(ask(metric, at - day, at, None).is_empty());
        }
        for (from, to, n) in [
            (at, at - day, None),
            (f64::MIN, f64::MAX, Some(0.0)),
            (at, f64::MIN, None),
            (f64::NAN, f64::NAN, Some(-5.0)),
            (0.0, 1e300, Some(1e300)),
        ] {
            assert!(ask("cpu_total", from, to, n).len() <= 2001);
            ask("cpu_cores", from, to, n);
        }
    }
}
