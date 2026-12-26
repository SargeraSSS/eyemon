use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use eyemon_core::apps::{App, Catalog, Entry, Member, Window, group, steam_game, steam_window};
use eyemon_core::reading::ProcInfo;

use crate::terminate::Stat;

const CATALOG_CHECK: Duration = Duration::from_secs(60);
const SETTLED_AFTER_S: u64 = 10;
const KTHREADD: u32 = 2;

struct Seen {
    started: u64,
    name: String,
    start: u64,
    cgroup: String,
}

pub struct Scanner {
    dirs: Vec<PathBuf>,
    libraries: Vec<PathBuf>,
    catalog: Catalog,
    stamp: Vec<Option<SystemTime>>,
    checked: Option<Instant>,
    games: HashMap<u32, String>,
    seen: HashMap<u32, Seen>,
    page: u64,
}

impl Default for Scanner {
    fn default() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map_or_else(|| home.join(".local/share"), PathBuf::from);
        let shared = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
        let mut dirs = vec![data_home.clone(), data_home.join("flatpak/exports/share")];
        dirs.extend(shared.split(':').filter(|d| !d.is_empty()).map(Into::into));
        dirs.extend(
            [
                "/usr/local/share",
                "/usr/share",
                "/var/lib/flatpak/exports/share",
                "/var/lib/snapd/desktop",
            ]
            .map(PathBuf::from),
        );
        let mut unique = HashSet::new();
        dirs.retain(|d| unique.insert(d.clone()));
        let steam = [
            data_home.join("Steam"),
            home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
        ];
        Self::new(
            dirs.iter().map(|d| d.join("applications")).collect(),
            steam.iter().flat_map(|s| libraries(s)).collect(),
        )
    }
}

impl Scanner {
    pub fn new(dirs: Vec<PathBuf>, libraries: Vec<PathBuf>) -> Self {
        Scanner {
            dirs,
            libraries,
            catalog: Catalog::default(),
            stamp: Vec::new(),
            checked: None,
            games: HashMap::new(),
            seen: HashMap::new(),
            page: rustix::param::page_size() as u64,
        }
    }

    pub fn scan(&mut self, procs: &[ProcInfo], windows: &[Window], cores: usize) -> Vec<App> {
        self.refresh_catalog();
        self.learn_games(procs, windows);
        let me = std::process::id();
        let user = procs.iter().find(|p| p.pid == me).map(|p| p.user.as_str());
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let alive: HashSet<u32> = procs.iter().map(|p| p.pid).collect();
        self.seen.retain(|pid, _| alive.contains(pid));
        for p in procs.iter().filter(|p| Some(p.user.as_str()) == user) {
            let known = self.seen.get(&p.pid).is_some_and(|s| {
                s.started == p.started
                    && s.name == p.name
                    && p.started + SETTLED_AFTER_S < now
                    && !s.cgroup.is_empty()
            });
            if known {
                continue;
            }
            self.seen.remove(&p.pid);
            if let Some(stat) = Stat::read(p.pid) {
                let seen = Seen {
                    started: p.started,
                    name: p.name.clone(),
                    start: stat.start,
                    cgroup: cgroup(p.pid),
                };
                self.seen.insert(p.pid, seen);
            }
        }
        let members: Vec<Member<'_>> = procs
            .iter()
            .filter(|p| p.pid != KTHREADD && p.parent != KTHREADD)
            .map(|p| {
                let seen = self
                    .seen
                    .get(&p.pid)
                    .filter(|_| Some(p.user.as_str()) == user);
                let shared = seen.map_or(0, |_| shared_pages(p.pid) * self.page);
                Member {
                    pid: p.pid,
                    parent: p.parent,
                    start: seen.map_or(0, |s| s.start),
                    name: &p.name,
                    cmd: &p.cmd,
                    cgroup: seen.map_or("", |s| &s.cgroup),
                    mine: seen.is_some(),
                    stopped: p.stopped,
                    cpu_pct: p.cpu_pct,
                    private: p.mem_bytes.saturating_sub(shared),
                    shared: shared.min(p.mem_bytes),
                }
            })
            .collect();
        group(&members, windows, &self.catalog, cores)
    }

    fn refresh_catalog(&mut self) {
        if self.checked.is_some_and(|t| t.elapsed() < CATALOG_CHECK) {
            return;
        }
        let first = self.checked.is_none();
        self.checked = Some(Instant::now());
        let modified = |d: &PathBuf| fs::metadata(d).and_then(|m| m.modified()).ok();
        let stamp: Vec<_> = self.dirs.iter().map(modified).collect();
        if !first && stamp == self.stamp {
            return;
        }
        self.stamp = stamp;
        self.catalog = Catalog::new(entries(&self.dirs));
        self.catalog.games = self.games.clone();
    }

    fn learn_games(&mut self, procs: &[ProcInfo], windows: &[Window]) {
        let running = procs
            .iter()
            .filter_map(|p| steam_game(&p.cmd))
            .chain(windows.iter().filter_map(|w| steam_window(&w.class)));
        for id in running {
            if !self.games.contains_key(&id)
                && let Some(name) = self.libraries.iter().find_map(|l| game_name(l, id))
            {
                self.games.insert(id, name.clone());
                self.catalog.games.insert(id, name);
            }
        }
    }
}

fn entries(dirs: &[PathBuf]) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mut ids = HashSet::new();
    for dir in dirs {
        let Ok(files) = fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = files.filter_map(|f| Some(f.ok()?.path())).collect();
        files.sort();
        for file in files {
            if file.extension().is_none_or(|e| e != "desktop") {
                continue;
            }
            let Some(id) = file.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if ids.insert(id.to_owned())
                && let Ok(text) = fs::read_to_string(&file)
            {
                out.extend(Entry::parse(id, &text));
            }
        }
    }
    out
}

fn quoted(line: &str, key: &str) -> Option<String> {
    let rest = line.trim().strip_prefix(&format!("\"{key}\""))?;
    Some(rest.trim().trim_matches('"').to_owned())
}

fn libraries(steam: &Path) -> Vec<PathBuf> {
    let list = steam.join("steamapps/libraryfolders.vdf");
    fs::read_to_string(list)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| quoted(l, "path"))
        .map(PathBuf::from)
        .collect()
}

fn game_name(library: &Path, id: u32) -> Option<String> {
    let manifest = library.join(format!("steamapps/appmanifest_{id}.acf"));
    fs::read_to_string(manifest)
        .ok()?
        .lines()
        .find_map(|l| quoted(l, "name"))
}

fn cgroup(pid: u32) -> String {
    fs::read_to_string(format!("/proc/{pid}/cgroup"))
        .ok()
        .and_then(|t| Some(t.lines().find_map(|l| l.strip_prefix("0::"))?.to_owned()))
        .unwrap_or_default()
}

fn shared_pages(pid: u32) -> u64 {
    fs::read_to_string(format!("/proc/{pid}/statm"))
        .ok()
        .and_then(|t| t.split(' ').nth(2)?.parse().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Source;
    use crate::processes::ProcessSource;
    use eyemon_core::apps::SYSTEM;
    use eyemon_core::reading::Reading;

    #[test]
    fn finds_entries_and_game_names() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let entry = |name: &str| format!("[Desktop Entry]\nName={name}\nExec=x\n");
        fs::write(a.join("x.desktop"), entry("Mine")).unwrap();
        fs::write(b.join("x.desktop"), entry("Theirs")).unwrap();
        fs::write(b.join("y.desktop"), entry("Other")).unwrap();
        fs::write(b.join("broken.desktop"), "nothing").unwrap();
        fs::write(b.join("mimeinfo.cache"), entry("No")).unwrap();
        let names: Vec<String> = entries(&[a, b, dir.path().join("missing")])
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["Mine", "Other"]);

        let steam = dir.path().join("Steam");
        fs::create_dir_all(steam.join("steamapps")).unwrap();
        let folders = format!("\"0\"\n{{\n\t\"path\"\t\t\"{}\"\n}}\n", steam.display());
        fs::write(steam.join("steamapps/libraryfolders.vdf"), folders).unwrap();
        let manifest = "\"AppState\"\n{\n\t\"appid\"\t\"7\"\n\t\"name\"\t\t\"Half-Life 3\"\n}\n";
        fs::write(steam.join("steamapps/appmanifest_7.acf"), manifest).unwrap();
        assert_eq!(libraries(&steam), std::slice::from_ref(&steam));
        assert_eq!(game_name(&steam, 7).as_deref(), Some("Half-Life 3"));
        assert_eq!(game_name(&steam, 8), None);
    }

    #[test]
    fn scans_this_machine() {
        let mut source = ProcessSource::new(Duration::from_secs(1)).unwrap();
        let Reading::Processes(procs) = source.sample().unwrap() else {
            panic!("wrong reading")
        };
        let apps = Scanner::default().scan(&procs, &[], 1);
        let system = apps.iter().find(|a| &*a.id == SYSTEM).unwrap();
        assert!(!system.closable && system.members.is_empty());
        for app in apps.iter().filter(|a| a.closable) {
            assert_eq!(app.members.len(), app.procs);
            assert!(app.members.iter().all(|m| m.start() > 0), "{app:?}");
        }
    }
}
