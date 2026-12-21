//! The flight recorder: the last minutes of everything eyemon showed, one
//! frame a second, and a cursor that rewinds through them.
//!
//! A frame is a [`Snapshot`] without its histories; they are put together
//! again from the frames before it, so a quarter of an hour stays small.
//! Pure logic: time is passed in, and drawing is up to the caller.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use crate::model::{Event, Level, MetricId};
use crate::reading::ProcInfo;
use crate::state::Snapshot;
use crate::target::{TARGET_HISTORY, TargetStatus};

/// One frame per this much time.
pub const EVERY: Duration = Duration::from_secs(1);
/// A quarter of an hour.
pub const KEEP: usize = 15 * 60;
/// Processes kept per frame: the busiest ones, and the largest ones.
const BUSIEST: usize = 30;
const LARGEST: usize = 10;

type Procs = Arc<[ProcInfo]>;

struct Frame {
    at: SystemTime,
    now: Instant,
    snap: Snapshot,
}

/// A moment in the past, as the cursor sees it.
#[derive(Debug, Clone)]
pub struct View {
    pub snap: Arc<Snapshot>,
    /// Wall clock of the frame.
    pub at: SystemTime,
    /// The frame's "now", for everything that measures time since something.
    pub now: Instant,
    /// How long before the newest frame it was.
    pub back: Duration,
}

/// One column of the timeline: the worst of the frames that fall into it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    pub level: Level,
    /// The highest CPU load, percent.
    pub cpu_pct: f32,
}

pub struct Flight {
    capacity: usize,
    every: Duration,
    frames: VecDeque<Frame>,
    /// Number of the oldest frame kept; frames are numbered from 0 for good,
    /// so the cursor stays on its frame while new ones arrive.
    first: u64,
    /// When the next frame is due.
    due: Option<Instant>,
    /// The frame being looked at; `None` is live.
    cursor: Option<u64>,
    /// The last process list as it came, and what was kept of it.
    procs: Option<(Procs, Procs)>,
    /// The frame rebuilt last, because it is asked for on every redraw.
    rebuilt: Option<(u64, Arc<Snapshot>)>,
}

impl Default for Flight {
    fn default() -> Self {
        Self::new(KEEP, EVERY)
    }
}

impl Flight {
    pub fn new(capacity: usize, every: Duration) -> Self {
        Flight {
            capacity: capacity.max(1),
            every: every.max(Duration::from_millis(1)),
            frames: VecDeque::new(),
            first: 0,
            due: None,
            cursor: None,
            procs: None,
            rebuilt: None,
        }
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Time between two frames.
    pub fn every(&self) -> Duration {
        self.every
    }

    /// Keeps the live `snap` if a frame is due; returns whether it was. Goes on
    /// while rewound. Call it as often as convenient.
    pub fn record(&mut self, snap: &Snapshot, at: SystemTime, now: Instant) -> bool {
        if self.due.is_some_and(|due| now < due) {
            return false;
        }
        // Steady even when the calls are not; after a pause, start over.
        self.due = Some(match self.due {
            Some(due) if now < due + self.every => due + self.every,
            _ => now + self.every,
        });
        let stripped = self.strip(snap);
        if self.frames.len() == self.capacity {
            self.frames.pop_front();
            self.first += 1;
        }
        self.frames.push_back(Frame {
            at,
            now,
            snap: stripped,
        });
        // The frame under the cursor is gone: the oldest one is the closest.
        self.cursor = self.cursor.map(|c| c.max(self.first));
        true
    }

    fn strip(&mut self, snap: &Snapshot) -> Snapshot {
        let procs = match &self.procs {
            Some((seen, kept)) if Arc::ptr_eq(seen, &snap.procs) => kept.clone(),
            _ => {
                let kept = keep_procs(&snap.procs);
                self.procs = Some((snap.procs.clone(), kept.clone()));
                kept
            }
        };
        // Events change rarely, but every snapshot carries its own copy.
        let last: Option<&Arc<[Event]>> = self.frames.back().map(|f| &f.snap.events);
        let events = match last {
            Some(last) if **last == *snap.events => last.clone(),
            _ => snap.events.clone(),
        };
        let targets: Vec<TargetStatus> = snap
            .targets
            .iter()
            .map(|t| TargetStatus {
                history: t.history.last().copied().into_iter().collect(),
                ..t.clone()
            })
            .collect();
        Snapshot {
            procs,
            events,
            targets: targets.into(),
            history: BTreeMap::new(),
            ..snap.clone()
        }
    }

    fn newest(&self) -> Option<u64> {
        (!self.frames.is_empty()).then(|| self.first + self.frames.len() as u64 - 1)
    }

    fn frame(&self, number: u64) -> Option<&Frame> {
        self.frames.get(number.checked_sub(self.first)? as usize)
    }

    /// Whether the past is shown.
    pub fn is_rewound(&self) -> bool {
        self.cursor.is_some()
    }

    /// Back to live.
    pub fn go_live(&mut self) {
        self.cursor = None;
        self.rebuilt = None;
    }

    /// Goes back in time. Stops at the oldest frame.
    pub fn back(&mut self, by: Duration) {
        let Some(newest) = self.newest() else { return };
        let from = self.cursor.unwrap_or(newest);
        let to = from.saturating_sub(self.frames_in(by)).max(self.first);
        self.cursor = Some(to);
    }

    /// Goes forward in time; reaching the newest frame is live again.
    pub fn forward(&mut self, by: Duration) {
        let Some(from) = self.cursor else { return };
        self.look_at(from.saturating_add(self.frames_in(by)));
    }

    /// At least one: a key press always moves.
    fn frames_in(&self, time: Duration) -> u64 {
        ((time.as_secs_f64() / self.every.as_secs_f64()).round() as u64).max(1)
    }

    fn look_at(&mut self, number: u64) {
        match self.newest() {
            Some(newest) if number < newest => self.cursor = Some(number.max(self.first)),
            _ => self.go_live(),
        }
    }

    /// The moment under the cursor; `None` when live.
    pub fn view(&mut self) -> Option<View> {
        let number = self.cursor?;
        let snap = match &self.rebuilt {
            Some((n, snap)) if *n == number => snap.clone(),
            _ => {
                let snap = Arc::new(self.rebuild(number)?);
                self.rebuilt = Some((number, snap.clone()));
                snap
            }
        };
        let frame = self.frame(number)?;
        let newest = self.frames.back()?;
        Some(View {
            snap,
            at: frame.at,
            now: frame.now,
            back: newest.now.saturating_duration_since(frame.now),
        })
    }

    /// Frame `number` with its histories, from the frames up to it.
    fn rebuild(&self, number: u64) -> Option<Snapshot> {
        let mut snap = self.frame(number)?.snap.clone();
        let upto = (number - self.first) as usize + 1;
        let past = || self.frames.iter().take(upto).map(|f| &f.snap);

        let mut metrics: BTreeMap<MetricId, Vec<f32>> = BTreeMap::new();
        for s in past() {
            for (m, v) in &s.values {
                metrics.entry(*m).or_default().push(*v);
            }
        }
        snap.history = metrics.into_iter().map(|(m, v)| (m, v.into())).collect();

        let mut targets = snap.targets.to_vec();
        for (i, target) in targets.iter_mut().enumerate() {
            // A target reports less often than frames are taken, and only a
            // new answer is a new point.
            let mut answered = None;
            let mut history = Vec::new();
            for t in past().filter_map(|s| s.targets.get(i)) {
                if t.last_ok != answered {
                    answered = t.last_ok;
                    history.extend(t.history.last());
                }
            }
            let skip = history.len().saturating_sub(TARGET_HISTORY);
            target.history = history[skip..].into();
        }
        snap.targets = targets.into();
        Some(snap)
    }

    /// The whole recording in `n` columns, the newest frame in the last one;
    /// `None` where nothing was recorded yet.
    pub fn timeline(&self, n: usize) -> Vec<Option<Moment>> {
        (0..n)
            .map(|column| {
                let (from, to) = self.ages(column, n);
                let newest = self.frames.len();
                (from..to)
                    .filter_map(|age| self.frames.get(newest.checked_sub(age + 1)?))
                    .map(|f| Moment {
                        level: f.snap.level,
                        cpu_pct: f.snap.value(MetricId::CpuTotal).unwrap_or(0.0),
                    })
                    .reduce(|a, b| Moment {
                        level: a.level.max(b.level),
                        cpu_pct: a.cpu_pct.max(b.cpu_pct),
                    })
            })
            .collect()
    }

    /// Ages (0 is the newest frame) that fall into a column of `n`: `from..to`.
    fn ages(&self, column: usize, n: usize) -> (usize, usize) {
        let from_right = n - 1 - column;
        let from = from_right * self.capacity / n;
        (from, ((from_right + 1) * self.capacity / n).max(from + 1))
    }

    /// The timeline column of the cursor; `None` when live.
    pub fn cursor_column(&self, n: usize) -> Option<usize> {
        let age = (self.newest()? - self.cursor?) as usize;
        (0..n).rev().find(|c| {
            let (from, to) = self.ages(*c, n);
            (from..to).contains(&age)
        })
    }

    /// Goes to a timeline column, e.g. one that was clicked. The last one is
    /// live, and a column before the recording is its beginning.
    pub fn seek(&mut self, column: usize, n: usize) {
        let Some(newest) = self.newest().filter(|_| n > 0) else {
            return;
        };
        if column + 1 >= n {
            return self.go_live();
        }
        let (age, _) = self.ages(column, n);
        self.look_at(newest.saturating_sub(age as u64).max(self.first));
    }

    /// CPU of the processes `which` picks, added up, in the last `n` frames up
    /// to the cursor. 0 where they were not among the busiest.
    pub fn cpu_of(&self, n: usize, which: impl Fn(&ProcInfo) -> bool) -> Vec<f32> {
        let upto = match (self.cursor, self.newest()) {
            (Some(c), _) => (c - self.first) as usize + 1,
            (None, Some(_)) => self.frames.len(),
            (None, None) => 0,
        };
        self.frames
            .range(upto.saturating_sub(n)..upto)
            .map(|f| {
                let procs = f.snap.procs.iter();
                procs.filter(|p| which(p)).map(|p| p.cpu_pct).sum()
            })
            .collect()
    }
}

/// The busiest and the largest processes, in the order they came.
fn keep_procs(procs: &[ProcInfo]) -> Procs {
    if procs.len() <= BUSIEST + LARGEST {
        return procs.into();
    }
    let top = |n: usize, better: &dyn Fn(&ProcInfo, &ProcInfo) -> std::cmp::Ordering| {
        let mut order: Vec<usize> = (0..procs.len()).collect();
        order.sort_by(|a, b| better(&procs[*a], &procs[*b]));
        order.truncate(n);
        order
    };
    let mut keep = top(BUSIEST, &|a, b| b.cpu_pct.total_cmp(&a.cpu_pct));
    keep.extend(top(LARGEST, &|a, b| b.mem_bytes.cmp(&a.mem_bytes)));
    keep.sort_unstable();
    keep.dedup();
    keep.into_iter().map(|i| procs[i].clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Severity;
    use crate::preset::Preset;
    use crate::reading::{Reading, SourceId, SourceMsg, SystemReading};
    use crate::state::StateEngine;
    use crate::target::{CheckResult, Target, TargetUpdate};

    const SEC: Duration = Duration::from_secs(1);

    fn proc(pid: u32, cpu: f32, mem: u64) -> ProcInfo {
        ProcInfo {
            pid,
            user: "u".into(),
            cpu_pct: cpu,
            mem_bytes: mem,
            mem_pct: 0.0,
            name: format!("p{pid}"),
            cmd: String::new(),
        }
    }

    /// A frame whose CPU load is its number.
    fn snap(i: u32) -> Snapshot {
        Snapshot {
            seq: u64::from(i),
            values: [(MetricId::CpuTotal, i as f32)].into(),
            procs: vec![proc(1, i as f32, 0), proc(2, 1.0, 0)].into(),
            ..Snapshot::default()
        }
    }

    /// `n` frames, one a second.
    fn recorded(capacity: usize, n: u32) -> (Flight, Instant) {
        let mut f = Flight::new(capacity, SEC);
        let t0 = Instant::now();
        for i in 0..n {
            assert!(f.record(&snap(i), SystemTime::now(), t0 + SEC * i));
        }
        (f, t0)
    }

    fn cpu(f: &mut Flight) -> f32 {
        f.view().unwrap().snap.value(MetricId::CpuTotal).unwrap()
    }

    #[test]
    fn one_frame_a_second_however_often_it_is_asked() {
        let mut f = Flight::new(100, SEC);
        let t0 = Instant::now();
        let wall = SystemTime::now();
        // 10 s at 30 fps, never exactly on a second.
        for i in 0..300u32 {
            f.record(&snap(i), wall, t0 + Duration::from_millis(33) * i);
        }
        assert_eq!(f.len(), 10);
        // A long pause gives one frame, not a burst that catches up.
        let later = t0 + SEC * 60;
        assert!(f.record(&snap(0), wall, later));
        assert!(!f.record(&snap(0), wall, later + SEC / 2));
        assert!(f.record(&snap(0), wall, later + SEC));
    }

    #[test]
    fn rewinding_and_coming_back() {
        let (mut f, t0) = recorded(100, 20);
        assert!(f.view().is_none(), "live");
        f.back(SEC * 5);
        let v = f.view().unwrap();
        assert_eq!(v.snap.value(MetricId::CpuTotal), Some(14.0));
        assert_eq!((v.back, v.now), (SEC * 5, t0 + SEC * 14));
        f.forward(SEC * 2);
        assert_eq!(cpu(&mut f), 16.0);
        f.back(SEC * 1000);
        assert_eq!(cpu(&mut f), 0.0, "stops at the oldest");
        f.forward(SEC * 1000);
        assert!(!f.is_rewound(), "past the newest is live");
        f.forward(SEC);
        assert!(!f.is_rewound());
        // The last step onto the newest frame is live too.
        f.back(SEC);
        f.forward(SEC);
        assert!(!f.is_rewound());
        f.back(Duration::ZERO);
        assert_eq!(cpu(&mut f), 18.0, "always at least one frame");
        f.go_live();
        assert!(f.view().is_none());
    }

    #[test]
    fn nothing_recorded_cannot_be_rewound() {
        let mut f = Flight::default();
        f.back(SEC);
        f.seek(0, 10);
        assert!(!f.is_rewound() && f.view().is_none() && f.is_empty());
        assert_eq!(f.timeline(3), [None, None, None]);
        assert_eq!(f.cursor_column(3), None);
        assert!(f.cpu_of(5, |_| true).is_empty());
        assert!(f.timeline(0).is_empty());
    }

    #[test]
    fn the_cursor_stays_on_its_frame_until_that_is_dropped() {
        let (mut f, t0) = recorded(10, 10);
        f.back(SEC * 4);
        assert_eq!(cpu(&mut f), 5.0);
        for i in 10..15 {
            f.record(&snap(i), SystemTime::now(), t0 + SEC * i);
        }
        assert_eq!((f.len(), cpu(&mut f)), (10, 5.0));
        for i in 15..17 {
            f.record(&snap(i), SystemTime::now(), t0 + SEC * i);
        }
        assert_eq!(cpu(&mut f), 7.0, "the oldest one left");
        assert_eq!(f.view().unwrap().back, SEC * 9);
    }

    #[test]
    fn histories_are_rebuilt_up_to_the_frame() {
        let (mut f, _) = recorded(100, 20);
        assert!(f.frames.iter().all(|f| f.snap.history.is_empty()));
        f.back(SEC * 15);
        let v = f.view().unwrap();
        assert_eq!(
            v.snap.history(MetricId::CpuTotal),
            [0.0, 1.0, 2.0, 3.0, 4.0]
        );
    }

    /// The same moment, live and rewound, through the real engine.
    #[test]
    fn a_rewound_frame_equals_what_was_live() {
        let preset = Preset::default_preset();
        let mut e = StateEngine::new(900, &preset);
        e.register(SourceId::System, SEC);
        let api = e.add_target(Target::check("api", SEC * 3, 1000, &preset));
        let t0 = Instant::now();
        let mut f = Flight::default();
        let mut live = Vec::new();
        for i in 0..30u32 {
            let at = t0 + SEC * i;
            e.on_msg(SourceMsg::Sample {
                source: SourceId::System,
                at,
                reading: Reading::System(SystemReading {
                    cpu_pct: (i * 7 % 100) as f32,
                    ram_total: 100,
                    ram_used: u64::from(i),
                    ..SystemReading::default()
                }),
            });
            // Less often than the frames, and failing for a while.
            if i % 3 == 0 {
                e.on_msg(SourceMsg::Target {
                    index: api,
                    at,
                    update: TargetUpdate::Check(CheckResult {
                        ok: !(9..21).contains(&i),
                        status: Some(200),
                        latency_ms: 50.0, // the same answer twice is two points
                        error: None,
                    }),
                });
            }
            let s = e.snapshot(at);
            f.record(&s, SystemTime::now(), at);
            live.push(s);
        }
        for back in [1u32, 8, 14, 29] {
            f.go_live();
            f.back(SEC * back);
            let (then, live) = (f.view().unwrap().snap, &live[29 - back as usize]);
            assert_eq!(then.history, live.history, "{back} s back");
            assert_eq!(then.values, live.values);
            assert_eq!(then.targets, live.targets);
            assert_eq!(then.events, live.events);
            assert_eq!((then.level, then.seq), (live.level, live.seq));
        }
    }

    #[test]
    fn unchanged_events_and_processes_are_shared() {
        let mut f = Flight::new(10, SEC);
        let t0 = Instant::now();
        let mut s = snap(1);
        s.events = vec![Event::note(Severity::Info, "eyemon", "hi")].into();
        f.record(&s, SystemTime::now(), t0);
        // Equal, but its own copy, as the engine makes them.
        s.events = s.events.to_vec().into();
        f.record(&s, SystemTime::now(), t0 + SEC);
        let [a, b] = [&f.frames[0].snap, &f.frames[1].snap];
        assert!(Arc::ptr_eq(&a.events, &b.events));
        assert!(Arc::ptr_eq(&a.procs, &b.procs));
    }

    #[test]
    fn a_frame_keeps_the_busiest_and_the_largest_processes() {
        let procs: Vec<ProcInfo> = (0..400u32)
            .map(|i| proc(i, 400.0 - i as f32, u64::from(i)))
            .collect();
        let kept = keep_procs(&procs);
        assert_eq!(kept.len(), BUSIEST + LARGEST);
        assert_eq!((kept[0].pid, kept[BUSIEST - 1].pid), (0, 29));
        assert_eq!((kept[BUSIEST].pid, kept.last().unwrap().pid), (390, 399));
    }

    #[test]
    fn the_timeline_shows_the_worst_of_each_column() {
        let (mut f, t0) = recorded(100, 20);
        let mut s = snap(20);
        s.level = Level::Critical;
        f.record(&s, SystemTime::now(), t0 + SEC * 20);
        // 100 frames in 10 columns; 21 frames fill two and a bit.
        let line = f.timeline(10);
        assert!(line[..7].iter().all(Option::is_none));
        let m = |level, cpu_pct| Some(Moment { level, cpu_pct });
        assert_eq!(line[7], m(Level::Calm, 0.0));
        assert_eq!(line[8], m(Level::Calm, 10.0));
        assert_eq!(line[9], m(Level::Critical, 20.0));
        // More columns than frames: every column still has its frame.
        assert!(f.timeline(250)[200..].iter().all(Option::is_some));
    }

    #[test]
    fn seeking_lands_in_the_clicked_column() {
        for n in [7, 10, 100, 250] {
            let (mut f, _) = recorded(100, 100);
            for column in 0..n - 1 {
                f.seek(column, n);
                let Some(landed) = f.cursor_column(n) else {
                    // Several columns of the newest frame: all of them are live.
                    assert!(n > 100 && column >= n - 3, "column {column} of {n}");
                    continue;
                };
                assert_eq!(f.ages(landed, n).0, f.ages(column, n).0, "{column} of {n}");
            }
            f.seek(n - 1, n);
            assert!(!f.is_rewound());
        }
        let (mut f, _) = recorded(100, 20);
        f.seek(0, 10);
        assert_eq!(cpu(&mut f), 0.0, "before the recording is its beginning");
    }

    #[test]
    fn cpu_of_a_process_up_to_the_cursor() {
        let (mut f, _) = recorded(100, 10);
        assert_eq!(f.cpu_of(3, |p| p.pid == 1), [7.0, 8.0, 9.0]);
        assert_eq!(f.cpu_of(3, |_| true), [8.0, 9.0, 10.0], "added up");
        assert_eq!(f.cpu_of(2, |p| p.pid == 77), [0.0, 0.0]);
        f.back(SEC * 7);
        assert_eq!(f.cpu_of(50, |p| p.pid == 1), [0.0, 1.0, 2.0]);
    }
}
