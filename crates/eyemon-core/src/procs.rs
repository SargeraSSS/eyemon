use crate::reading::ProcInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Cpu,
    Mem,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Query<'a> {
    pub filter: &'a str,
    pub sort: Sort,
    pub grouped: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row<'a> {
    pub first: &'a ProcInfo,
    pub count: usize,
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
            ..ProcInfo::default()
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
        assert_eq!(pids(&r), [21, 10, 30]);
        assert_eq!((r[0].count, r[0].cpu_pct, r[0].mem_bytes), (3, 105.0, 350));
        assert!((r[0].mem_pct - 35.0).abs() < 1e-3);
        assert_eq!(r[1], Row::from(&procs[0]));
        let sum = |r: &[Row]| r.iter().map(|r| r.mem_bytes).sum::<u64>();
        assert_eq!(sum(&r), sum(&rows(&procs, Query::default())));
        assert_eq!(r.iter().map(|r| r.count).sum::<usize>(), procs.len());
    }
}
