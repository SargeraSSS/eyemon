//! The process list as people read it: filtered, sorted, grouped by name, and
//! the rules for terminating one of them. Pure logic; the signal itself is
//! sent by `eyemon-sources`.

use crate::reading::ProcInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Cpu,
    Mem,
}

/// Which processes to list, and how.
#[derive(Debug, Clone, Copy, Default)]
pub struct Query<'a> {
    /// Part of the name or the command line, in any case; empty lists all.
    pub filter: &'a str,
    pub sort: Sort,
    /// One row per name, e.g. all the processes of a browser together.
    pub grouped: bool,
}

/// One line of the list: a process, or several with the same name.
#[derive(Debug, Clone, PartialEq)]
pub struct Row<'a> {
    /// The process, or the busiest one of the group.
    pub first: &'a ProcInfo,
    /// How many processes the row stands for.
    pub count: usize,
    /// Added up. Shared memory counts once per process, as in the sum of a
    /// column in top, so a group may look larger than it is.
    pub cpu_pct: f32,
    pub mem_bytes: u64,
    pub mem_pct: f32,
}

impl<'a> From<&'a ProcInfo> for Row<'a> {
    fn from(p: &'a ProcInfo) -> Self {
        Row {
            first: p,
            count: 1,
            cpu_pct: p.cpu_pct,
            mem_bytes: p.mem_bytes,
            mem_pct: p.mem_pct,
        }
    }
}

/// The rows of `procs`, the busiest (or largest) first.
pub fn rows<'a>(procs: &'a [ProcInfo], query: Query<'_>) -> Vec<Row<'a>> {
    let needle = query.filter.to_lowercase();
    let found = procs.iter().filter(|p| {
        needle.is_empty()
            || p.cmd.to_lowercase().contains(&needle)
            || p.name.to_lowercase().contains(&needle)
    });
    let mut rows: Vec<Row<'a>> = if query.grouped {
        group(found)
    } else {
        found.map(Row::from).collect()
    };
    // Stable: equal rows keep the order of the source and do not swap places.
    match query.sort {
        Sort::Cpu => rows.sort_by(|a, b| b.cpu_pct.total_cmp(&a.cpu_pct)),
        Sort::Mem => rows.sort_by_key(|r| std::cmp::Reverse(r.mem_bytes)),
    }
    rows
}

fn group<'a>(procs: impl Iterator<Item = &'a ProcInfo>) -> Vec<Row<'a>> {
    let mut rows: Vec<Row<'a>> = Vec::new();
    let mut at = std::collections::HashMap::new();
    for p in procs {
        let i = *at.entry(p.name.as_str()).or_insert(rows.len());
        let Some(row) = rows.get_mut(i) else {
            rows.push(Row::from(p));
            continue;
        };
        if p.cpu_pct > row.first.cpu_pct {
            row.first = p;
        }
        row.count += 1;
        row.cpu_pct += p.cpu_pct;
        row.mem_bytes += p.mem_bytes;
        row.mem_pct += p.mem_pct;
    }
    rows
}

/// A process somebody chose to terminate. Only [`choose`] makes one, so what
/// it refuses, such as the made-up processes of a demo, never gets a signal.
///
/// Keep it while asking for confirmation: the list moves on in the meantime,
/// and the answer must be about the process that was asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Victim {
    pid: u32,
    name: String,
}

impl Victim {
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// The name the pid had; whoever sends the signal checks it again.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Why a row cannot be terminated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("the processes of a demo are made up")]
    Demo,
    #[error("this is the past: go back to live first")]
    Rewound,
    #[error("{0} processes in one row: ungroup them and choose one")]
    Group(usize),
    #[error("the system cannot run without it")]
    Vital,
}

/// Where the list with the chosen row comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Origin {
    /// `--simulate`: its pids may belong to real processes.
    pub demo: bool,
    /// The flight recorder shows the past: the pid may be somebody else's now.
    pub rewound: bool,
}

/// Chooses the process of `row` to be terminated, once that is confirmed.
pub fn choose(row: &Row<'_>, origin: Origin) -> Result<Victim, Refusal> {
    if origin.demo {
        return Err(Refusal::Demo);
    }
    if origin.rewound {
        return Err(Refusal::Rewound);
    }
    if row.count != 1 {
        return Err(Refusal::Group(row.count));
    }
    // 1 is init, 2 the parent of the kernel's own threads.
    if row.first.pid <= 2 {
        return Err(Refusal::Vital);
    }
    Ok(Victim {
        pid: row.first.pid,
        name: row.first.name.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, name: &str, cpu: f32, mem: u64) -> ProcInfo {
        ProcInfo {
            pid,
            user: "u".into(),
            cpu_pct: cpu,
            mem_bytes: mem,
            mem_pct: mem as f32 / 10.0,
            name: name.into(),
            cmd: format!("/usr/bin/{name} --flag"),
        }
    }

    fn list() -> Vec<ProcInfo> {
        vec![
            proc(10, "game", 90.0, 300),
            proc(20, "firefox", 40.0, 100),
            proc(21, "firefox", 60.0, 200),
            proc(30, "bash", 0.0, 5),
            proc(22, "firefox", 5.0, 50),
        ]
    }

    fn pids(rows: &[Row]) -> Vec<u32> {
        rows.iter().map(|r| r.first.pid).collect()
    }

    #[test]
    fn sorted_and_filtered() {
        let procs = list();
        let all = rows(&procs, Query::default());
        assert_eq!(pids(&all), [10, 21, 20, 22, 30]);
        let q = |filter, sort| Query {
            filter,
            sort,
            grouped: false,
        };
        assert_eq!(pids(&rows(&procs, q("FIRE", Sort::Mem))), [21, 20, 22]);
        assert_eq!(pids(&rows(&procs, q("bin/ba", Sort::Cpu))), [30]);
        assert!(rows(&procs, q("nothing", Sort::Cpu)).is_empty());
    }

    #[test]
    fn a_group_adds_up_and_is_sorted_by_its_sum() {
        let procs = list();
        let q = Query {
            grouped: true,
            ..Query::default()
        };
        let r = rows(&procs, q);
        // Three firefoxes together are busier than the game.
        assert_eq!(pids(&r), [21, 10, 30]);
        assert_eq!((r[0].count, r[0].cpu_pct, r[0].mem_bytes), (3, 105.0, 350));
        assert!((r[0].mem_pct - 35.0).abs() < 1e-3);
        assert_eq!(r[1], Row::from(&procs[0]));
        // Grouping loses nothing.
        let sum = |r: &[Row]| r.iter().map(|r| r.mem_bytes).sum::<u64>();
        assert_eq!(sum(&r), sum(&rows(&procs, Query::default())));
        assert_eq!(r.iter().map(|r| r.count).sum::<usize>(), procs.len());
    }

    #[test]
    fn only_one_live_real_process_can_be_chosen() {
        let procs = list();
        let live = Origin::default();
        let row = Row::from(&procs[0]);
        let v = choose(&row, live).unwrap();
        assert_eq!((v.pid(), v.name()), (10, "game"));

        let demo = Origin { demo: true, ..live };
        assert_eq!(choose(&row, demo), Err(Refusal::Demo));
        let rewound = Origin {
            rewound: true,
            ..live
        };
        assert_eq!(choose(&row, rewound), Err(Refusal::Rewound));

        let q = Query {
            grouped: true,
            ..Query::default()
        };
        let grouped = rows(&procs, q);
        assert_eq!(choose(&grouped[0], live), Err(Refusal::Group(3)));
        assert!(choose(&grouped[1], live).is_ok(), "a group of one is one");
        assert!(Refusal::Group(3).to_string().starts_with("3 processes"));

        for pid in [0, 1, 2] {
            let p = proc(pid, "systemd", 0.0, 1);
            assert_eq!(choose(&Row::from(&p), live), Err(Refusal::Vital));
        }
    }
}
