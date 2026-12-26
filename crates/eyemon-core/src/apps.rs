use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;

pub const SYSTEM: &str = "system";
pub const MAX_ROWS: usize = 40;
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Browser,
    Game,
    Editor,
    Terminal,
    Media,
    Chat,
    Dev,
    App,
    System,
}

impl Kind {
    pub fn from_categories(categories: &str) -> Self {
        const TABLE: [(&[&str], Kind); 7] = [
            (&["TerminalEmulator"], Kind::Terminal),
            (&["WebBrowser"], Kind::Browser),
            (&["Game"], Kind::Game),
            (
                &[
                    "InstantMessaging",
                    "Chat",
                    "Telephony",
                    "VideoConference",
                    "Email",
                ],
                Kind::Chat,
            ),
            (&["TextEditor", "IDE"], Kind::Editor),
            (
                &["AudioVideo", "Audio", "Video", "Player", "Music"],
                Kind::Media,
            ),
            (&["Development"], Kind::Dev),
        ];
        let has = |names: &[&str]| categories.split(';').any(|c| names.contains(&c.trim()));
        TABLE
            .iter()
            .find(|(names, _)| has(names))
            .map_or(Kind::App, |(_, kind)| *kind)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub exec: String,
    pub plain: bool,
    pub wm_class: Option<String>,
    pub hidden: bool,
    pub kind: Kind,
}

const LAUNCHERS: [&str; 5] = ["steam", "lutris", "heroic", "bottles", "minigalaxy"];
const WRAPPERS: [&str; 12] = [
    "sh",
    "bash",
    "xdg-open",
    "gtk-launch",
    "uwsm",
    "uwsm-app",
    "xdg-terminal-exec",
    "flatpak",
    "snap",
    "java",
    "electron",
    "sudo",
];

impl Entry {
    pub fn parse(id: &str, text: &str) -> Option<Self> {
        let mut fields: HashMap<&str, &str> = HashMap::new();
        let main = text
            .lines()
            .map(str::trim)
            .skip_while(|l| *l != "[Desktop Entry]")
            .skip(1)
            .take_while(|l| !l.starts_with('['));
        for (key, value) in main.filter_map(|l| l.split_once('=')) {
            fields.entry(key.trim()).or_insert(value.trim());
        }
        if fields.get("Type").is_some_and(|t| *t != "Application") {
            return None;
        }
        let get = |key: &str| fields.get(key).copied().unwrap_or_default();
        let yes = |key: &str| get(key) == "true";
        let mut words = get("Exec")
            .split_whitespace()
            .map(|w| w.trim_matches('"'))
            .skip_while(|w| *w == "env" || w.ends_with("/env") || w.contains('='));
        let exec = basename(words.next().unwrap_or_default()).to_owned();
        let plain = words.all(|w| w.starts_with('%') || w.starts_with('-'));
        let lower = id.to_lowercase();
        let kind = match Kind::from_categories(get("Categories")) {
            Kind::Game if LAUNCHERS.iter().any(|l| lower.contains(l)) => Kind::App,
            kind => kind,
        };
        let name = match (kind, get("Name")) {
            (_, "") => return None,
            (Kind::Terminal, _) => "Terminal",
            (_, name) => name,
        };
        Some(Entry {
            id: id.to_owned(),
            name: name.to_owned(),
            icon: get("Icon").to_owned(),
            exec,
            plain,
            wm_class: Some(get("StartupWMClass").to_owned()).filter(|c| !c.is_empty()),
            hidden: yes("NoDisplay") || yes("Hidden"),
            kind,
        })
    }
}

#[derive(Debug, Default)]
pub struct Catalog {
    entries: Vec<Entry>,
    by_name: HashMap<String, usize>,
    by_exec: HashMap<String, usize>,
    pub games: HashMap<u32, String>,
}

impl Catalog {
    pub fn new(entries: Vec<Entry>) -> Self {
        let mut by_name = HashMap::new();
        for (i, e) in entries.iter().enumerate() {
            by_name.entry(e.id.to_lowercase()).or_insert(i);
        }
        for (i, e) in entries.iter().enumerate() {
            if let Some(class) = &e.wm_class {
                by_name.entry(class.to_lowercase()).or_insert(i);
            }
        }
        let rank = |e: &Entry| {
            let last = e.id.rsplit('.').next().unwrap_or(&e.id);
            (last.eq_ignore_ascii_case(&e.exec), e.plain)
        };
        let mut by_exec: HashMap<String, usize> = HashMap::new();
        for (i, e) in entries.iter().enumerate() {
            if e.hidden || e.exec.is_empty() || is_wrapper(&e.exec) {
                continue;
            }
            let best = by_exec.entry(e.exec.clone()).or_insert(i);
            if rank(e) > rank(&entries[*best]) {
                *best = i;
            }
        }
        Catalog {
            entries,
            by_name,
            by_exec,
            games: HashMap::new(),
        }
    }

    fn named(&self, name: &str) -> Option<usize> {
        self.by_name
            .get(&name.to_lowercase())
            .or_else(|| self.by_exec.get(name))
            .copied()
    }
}

fn is_wrapper(exec: &str) -> bool {
    WRAPPERS.contains(&exec) || exec.starts_with("python") || exec.starts_with("omarchy-")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub pid: u32,
    pub class: String,
    pub title: String,
}

#[derive(Debug, Clone, Default)]
pub struct Member<'a> {
    pub pid: u32,
    pub parent: u32,
    pub start: u64,
    pub name: &'a str,
    pub cmd: &'a str,
    pub cgroup: &'a str,
    pub mine: bool,
    pub stopped: bool,
    pub cpu_pct: f32,
    pub private: u64,
    pub shared: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Victim {
    pub(crate) pid: u32,
    pub(crate) name: String,
    pub(crate) start: u64,
    pub(crate) helper: bool,
}

impl Victim {
    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn start(&self) -> u64 {
        self.start
    }

    pub fn helper(&self) -> bool {
        self.helper
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct App {
    pub id: Arc<str>,
    pub name: Arc<str>,
    pub icon: Arc<str>,
    pub kind: Kind,
    pub cpu_pct: f32,
    pub mem_bytes: u64,
    pub procs: usize,
    pub closable: bool,
    pub paused: bool,
    #[serde(skip)]
    pub members: Arc<[Victim]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("the apps of a simulation are made up")]
    Demo,
    #[error("this is the past: go back to live first")]
    Rewound,
    #[error("the system cannot run without it")]
    Vital,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Origin {
    pub demo: bool,
    pub rewound: bool,
}

pub fn choose(app: &App, origin: Origin) -> Result<&[Victim], Refusal> {
    if origin.demo {
        return Err(Refusal::Demo);
    }
    if origin.rewound {
        return Err(Refusal::Rewound);
    }
    if !app.closable || app.kind == Kind::System {
        return Err(Refusal::Vital);
    }
    Ok(&app.members)
}

pub fn is_protected(name: &str) -> bool {
    const NAMES: [&str; 33] = [
        "systemd",
        "init",
        "login",
        "sway",
        "niri",
        "river",
        "labwc",
        "wayfire",
        "cosmic-comp",
        "gnome-shell",
        "plasmashell",
        "ksmserver",
        "xorg",
        "xwayland",
        "quickshell",
        "qs",
        "waybar",
        "uwsm",
        "dbus-daemon",
        "pipewire",
        "pipewire-pulse",
        "wireplumber",
        "pulseaudio",
        "mako",
        "dunst",
        "swaync",
        "sddm",
        "gdm",
        "greetd",
        "seatd",
        "swaylock",
        "swayidle",
        "ssh-agent",
    ];
    const PREFIXES: [&str; 9] = [
        "hypr",
        "start-hypr",
        "kwin",
        "xdg-",
        "dbus-broker",
        "gnome-session",
        "gnome-keyring",
        "polkit",
        "eyemon",
    ];
    let name = name.trim_start_matches('.').to_lowercase();
    NAMES.contains(&name.as_str()) || PREFIXES.iter().any(|p| name.starts_with(p))
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn program(cmd: &str) -> &str {
    let mut words = cmd.split(' ');
    let first = basename(words.next().unwrap_or_default());
    if matches!(first, "sh" | "bash" | "node") || first.starts_with("python") {
        words
            .find(|w| !w.starts_with('-'))
            .map_or(first, |script| basename(script))
    } else {
        first
    }
}

pub fn steam_game(cmd: &str) -> Option<u32> {
    if !cmd.contains("SteamLaunch") {
        return None;
    }
    cmd.split(' ')
        .find_map(|w| w.strip_prefix("AppId="))?
        .parse()
        .ok()
}

pub fn steam_window(class: &str) -> Option<u32> {
    class
        .strip_prefix("steam_app_")?
        .parse()
        .ok()
        .filter(|id| *id != 0)
}

#[derive(Debug, PartialEq, Eq)]
enum Unit {
    App(String),
    Loose,
    Daemon,
}

fn unit(cgroup: &str) -> Unit {
    let Some(last) = cgroup
        .rsplit('/')
        .find(|c| c.ends_with(".scope") || c.ends_with(".service"))
    else {
        return Unit::Daemon;
    };
    let (stem, scope) = match last.strip_suffix(".scope") {
        Some(stem) => (stem, true),
        None => (last.trim_end_matches(".service"), false),
    };
    if let Some(rest) = stem.strip_prefix("app-") {
        let named = match rest.rsplit_once('-') {
            Some((named, _)) if scope => named,
            _ => rest.split('@').next().unwrap_or(rest),
        };
        return Unit::App(unescape(named.rsplit('-').next().unwrap_or(named)));
    }
    if let Some(rest) = stem.strip_prefix("dbus-") {
        let named = rest.split('@').next().unwrap_or(rest);
        return Unit::App(unescape(named.rsplit('-').next().unwrap_or(named)));
    }
    if let Some(rest) = stem.strip_prefix("snap.") {
        let named = rest.split('-').next().unwrap_or(rest);
        return Unit::App(named.replace('.', "_"));
    }
    if scope && stem != "init" {
        Unit::Loose
    } else {
        Unit::Daemon
    }
}

fn unescape(text: &str) -> String {
    let mut parts = text.split("\\x");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let code = part.get(..2).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (code, part.get(2..)) {
            (Some(code), Some(rest)) => {
                out.push(char::from(code));
                out.push_str(rest);
            }
            _ => out.push_str(part),
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Who {
    Game(u32),
    Entry(usize),
    Window(String),
    System,
}

struct Finder<'a> {
    procs: &'a [Member<'a>],
    at: HashMap<u32, usize>,
    windows: HashMap<u32, &'a Window>,
    catalog: &'a Catalog,
}

impl Finder<'_> {
    fn chain(&self, from: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(from), |i| self.at.get(&self.procs[*i].parent).copied())
            .take(MAX_DEPTH)
            .take_while(|i| self.procs[*i].mine)
    }

    fn class(&self, class: &str) -> Who {
        if let Some(id) = steam_window(class) {
            return Who::Game(id);
        }
        self.catalog
            .named(class)
            .map_or_else(|| Who::Window(class.to_owned()), Who::Entry)
    }

    fn find(&self, from: usize) -> Option<Who> {
        if let Some(id) = self.chain(from).find_map(|i| steam_game(self.procs[i].cmd)) {
            return Some(Who::Game(id));
        }
        let unit = unit(self.procs[from].cgroup);
        for i in self.chain(from) {
            let p = &self.procs[i];
            if is_protected(p.name) {
                return Some(Who::System);
            }
            if let Some(w) = self.windows.get(&p.pid).filter(|w| !w.class.is_empty()) {
                return Some(self.class(&w.class));
            }
            if unit != Unit::Daemon
                && let Some(entry) = self.catalog.by_exec.get(program(p.cmd))
            {
                return Some(Who::Entry(*entry));
            }
        }
        match unit {
            Unit::App(id) => self.catalog.named(&id).map(Who::Entry),
            Unit::Loose | Unit::Daemon => Some(Who::System),
        }
    }
}

pub fn group(
    procs: &[Member<'_>],
    windows: &[Window],
    catalog: &Catalog,
    cores: usize,
) -> Vec<App> {
    let finder = Finder {
        procs,
        at: procs.iter().enumerate().map(|(i, p)| (p.pid, i)).collect(),
        windows: windows.iter().map(|w| (w.pid, w)).collect(),
        catalog,
    };
    let found: Vec<Option<Who>> = (0..procs.len())
        .map(|i| {
            if procs[i].mine {
                finder.find(i)
            } else {
                Some(Who::System)
            }
        })
        .collect();
    let mut oldest: HashMap<&str, (u64, &Who)> = HashMap::new();
    for (p, who) in procs.iter().zip(&found) {
        if let Some(who) = who.as_ref().filter(|w| **w != Who::System) {
            let first = oldest.entry(p.cgroup).or_insert((p.start, who));
            if p.start < first.0 {
                *first = (p.start, who);
            }
        }
    }
    let mut groups: HashMap<Who, Vec<&Member<'_>>> = HashMap::new();
    groups.insert(Who::System, Vec::new());
    for (p, who) in procs.iter().zip(&found) {
        let who = who.clone().unwrap_or_else(|| {
            oldest
                .get(p.cgroup)
                .map_or(Who::System, |(_, who)| (*who).clone())
        });
        groups.entry(who).or_default().push(p);
    }
    let mut apps: Vec<App> = groups
        .into_iter()
        .map(|(who, members)| row(&who, &members, windows, catalog, cores))
        .collect();
    apps.sort_by(|a, b| a.id.cmp(&b.id));
    apps
}

fn row(
    who: &Who,
    members: &[&Member<'_>],
    windows: &[Window],
    catalog: &Catalog,
    cores: usize,
) -> App {
    let title = || {
        windows
            .iter()
            .find(|w| members.iter().any(|m| m.pid == w.pid) && !w.title.is_empty())
            .map(|w| w.title.clone())
    };
    let (id, name, icon, kind) = match who {
        Who::System => (
            SYSTEM.to_owned(),
            "System".to_owned(),
            String::new(),
            Kind::System,
        ),
        Who::Entry(i) => {
            let e = &catalog.entries[*i];
            (e.id.clone(), e.name.clone(), e.icon.clone(), e.kind)
        }
        Who::Game(id) => (
            format!("steam_app_{id}"),
            catalog
                .games
                .get(id)
                .cloned()
                .or_else(title)
                .unwrap_or_else(|| format!("Steam game {id}")),
            format!("steam_icon_{id}"),
            Kind::Game,
        ),
        Who::Window(class) => {
            let game = class.ends_with(".exe") || class.starts_with("steam_app_");
            let name = title().filter(|_| game).unwrap_or_else(|| pretty(class));
            let kind = if game { Kind::Game } else { Kind::App };
            (class.clone(), name, class.clone(), kind)
        }
    };
    let stopped = members.iter().filter(|m| m.stopped).count();
    let closable = kind != Kind::System;
    App {
        id: id.into(),
        name: name.into(),
        icon: icon.into(),
        kind,
        cpu_pct: members.iter().map(|m| m.cpu_pct).sum::<f32>() / cores.max(1) as f32,
        mem_bytes: members.iter().map(|m| m.private).sum::<u64>()
            + members.iter().map(|m| m.shared).max().unwrap_or(0),
        procs: members.len(),
        closable,
        paused: closable && stopped * 2 > members.len(),
        members: members
            .iter()
            .filter(|_| closable)
            .map(|m| Victim {
                pid: m.pid,
                name: m.name.to_owned(),
                start: m.start,
                helper: m.cmd.contains(" --type=") || m.cmd.contains(" -contentproc"),
            })
            .collect(),
    }
}

fn pretty(class: &str) -> String {
    let last = class.trim_end_matches(".exe");
    let last = last.rsplit('.').next().unwrap_or(last);
    let mut chars = last.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect::<String>())
        .unwrap_or_default()
        .replace(['-', '_'], " ")
}

#[derive(Debug, Default)]
pub struct Ranking {
    order: Vec<(Arc<str>, f32)>,
}

impl Ranking {
    const SMOOTH: f32 = 0.2;

    pub fn sort(&mut self, apps: &mut Vec<App>) {
        self.order
            .retain(|(id, _)| apps.iter().any(|a| a.id == *id));
        let mut new: Vec<&App> = Vec::new();
        for app in apps.iter() {
            match self.order.iter_mut().find(|(id, _)| *id == app.id) {
                Some((_, score)) => *score += (app.cpu_pct - *score) * Self::SMOOTH,
                None => new.push(app),
            }
        }
        new.sort_by(|a, b| {
            b.cpu_pct
                .total_cmp(&a.cpu_pct)
                .then(b.mem_bytes.cmp(&a.mem_bytes))
        });
        self.order
            .extend(new.into_iter().map(|a| (a.id.clone(), a.cpu_pct)));
        for _ in 0..self.order.len() {
            let mut moved = false;
            for i in 1..self.order.len() {
                if self.order[i].1 > self.order[i - 1].1 * 1.25 + 0.5 {
                    self.order.swap(i, i - 1);
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
        let place = |a: &App| {
            let at = self.order.iter().position(|(id, _)| *id == a.id);
            (a.kind == Kind::System, at)
        };
        apps.sort_by_key(place);
        if apps.len() > MAX_ROWS
            && let Some(system) = apps.pop()
        {
            apps.truncate(MAX_ROWS - 1);
            apps.push(system);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APPS: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice/";

    fn entry(id: &str, exec: &str, categories: &str) -> Entry {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={id} name\nExec={exec}\nIcon={id}\nCategories={categories}\n[Desktop Action x]\nName=No\n"
        );
        Entry::parse(id, &text).unwrap()
    }

    fn catalog() -> Catalog {
        let mut c = Catalog::new(vec![
            entry("Valheim", "steam steam://rungameid/892970", "Game;"),
            entry("firefox", "/usr/lib/firefox/firefox %u", "WebBrowser;"),
            entry("foot", "foot", "System;TerminalEmulator;"),
            entry("steam", "/usr/bin/steam %U", "Network;Game;"),
            entry("nvim", "nvim %F", "TextEditor;"),
            entry("org.telegram.desktop", "Telegram -- %U", "Chat;"),
            entry("org.fcitx.Fcitx5", "/usr/bin/fcitx5", "System;"),
            entry("org.quickshell", "qs", ""),
        ]);
        c.games.insert(892970, "Valheim".into());
        c
    }

    fn member<'a>(pid: u32, parent: u32, cmd: &'a str, cgroup: &'a str) -> Member<'a> {
        Member {
            pid,
            parent,
            start: u64::from(pid),
            name: program(cmd),
            cmd,
            cgroup,
            mine: true,
            cpu_pct: 12.0,
            private: 10,
            shared: 5,
            ..Member::default()
        }
    }

    fn window(pid: u32, class: &str) -> Window {
        Window {
            pid,
            class: class.into(),
            title: format!("{class} title"),
        }
    }

    fn find<'a>(apps: &'a [App], id: &str) -> &'a App {
        apps.iter()
            .find(|a| &*a.id == id)
            .unwrap_or_else(|| panic!("no {id} in {apps:#?}"))
    }

    #[test]
    fn units_name_their_app() {
        let app = |s: &str| Unit::App(s.to_owned());
        for (cgroup, expected) in [
            ("app-Hyprland-foot-74e444b9.scope", app("foot")),
            (
                "app-Hyprland-omarchy\\x2ddrive\\x2dautomount-e09c.scope",
                app("omarchy-drive-automount"),
            ),
            (
                "app-com.onepassword.OnePassword-1686.scope",
                app("com.onepassword.OnePassword"),
            ),
            (
                "app-easyeffects\\x2dservice@autostart.service",
                app("easyeffects-service"),
            ),
            (
                "a.slice/dbus-:1.1-org.telegram.desktop@0.service",
                app("org.telegram.desktop"),
            ),
            (
                "app-flatpak-org.mozilla.firefox-99.scope",
                app("org.mozilla.firefox"),
            ),
            ("snap.firefox.firefox-ab12.scope", app("firefox_firefox")),
            ("session-3.scope", Unit::Loose),
            ("init.scope", Unit::Daemon),
            ("omarchy-fcitx5.service", Unit::Daemon),
            ("", Unit::Daemon),
        ] {
            assert_eq!(unit(cgroup), expected, "{cgroup}");
        }
        assert_eq!(unescape("a\\x2db\\xzz"), "a-bzz");
    }

    #[test]
    fn processes_become_the_apps_people_know() {
        let foot = format!("{APPS}app-Hyprland-foot-1.scope");
        let fox = format!("{APPS}app-Hyprland-firefox-2.scope");
        let steam = format!("{APPS}app-Hyprland-gtk\\x2dlaunch-3.scope");
        let telegram = format!("{APPS}dbus-:1.1-org.telegram.desktop@0.service");
        let ime = format!("{APPS}omarchy-fcitx5.service");
        let watch = format!("{APPS}app-Hyprland-omarchy\\x2dwatch-4.scope");
        let session = "/user.slice/session.slice/wayland-wm@hyprland.desktop.service";
        let mut procs = vec![
            member(5, 1, "Hyprland", session),
            member(6, 5, "quickshell -n -p /usr/share/omarchy/shell", session),
            member(7, 6, "/bin/bash /usr/share/omarchy/bin/script", session),
            member(10, 5, "/usr/bin/foot", &foot),
            member(11, 10, "/usr/bin/bash", &foot),
            member(12, 11, "cargo build", &foot),
            member(13, 11, "nvim src/main.rs", &foot),
            member(14, 13, "rust-analyzer", &foot),
            member(15, 11, "eyemon serve", &foot),
            member(20, 5, "/usr/lib/firefox/firefox", &fox),
            member(21, 20, "/usr/lib/firefox/firefox-bin -contentproc -x", &fox),
            member(30, 1, "bash /home/me/Steam/steam.sh", &steam),
            member(31, 30, "/home/me/Steam/steamrt64/steam", &steam),
            member(32, 31, "./steamwebhelper --type=gpu", &steam),
            member(33, 31, "reaper SteamLaunch AppId=892970 -- valheim", &steam),
            member(34, 33, "./valheim.x86_64", &steam),
            member(40, 1, "/usr/bin/Telegram", &telegram),
            member(50, 1, "/usr/bin/fcitx5", &ime),
            member(
                60,
                1,
                "/bin/bash /usr/share/omarchy/bin/omarchy-watch",
                &watch,
            ),
            member(70, 5, "/opt/odd/odd-app", session),
        ];
        procs.push(Member {
            mine: false,
            ..member(80, 11, "sudo pacman -Syu", &foot)
        });
        let windows = [
            window(10, "foot"),
            window(20, "firefox"),
            window(34, "valheim.x86_64"),
            window(70, "org.odd.odd-app"),
        ];
        let apps = group(&procs, &windows, &catalog(), 12);
        let pids = |id: &str| {
            let mut pids: Vec<u32> = find(&apps, id).members.iter().map(|m| m.pid).collect();
            pids.sort_unstable();
            pids
        };
        assert_eq!(pids("foot"), [10, 11, 12]);
        assert_eq!(pids("nvim"), [13, 14]);
        assert_eq!(pids("firefox"), [20, 21]);
        assert_eq!(pids("steam"), [30, 31, 32]);
        assert_eq!(pids("steam_app_892970"), [33, 34]);
        assert_eq!(pids("org.telegram.desktop"), [40]);
        assert_eq!(pids("org.odd.odd-app"), [70]);
        assert_eq!(apps.len(), 8, "{apps:#?}");

        let system = find(&apps, SYSTEM);
        assert_eq!(system.procs, 7);
        assert!(!system.closable && system.members.is_empty());
        let game = find(&apps, "steam_app_892970");
        assert_eq!((&*game.name, game.kind), ("Valheim", Kind::Game));
        assert_eq!(&*game.icon, "steam_icon_892970");
        assert_eq!(find(&apps, "steam").kind, Kind::App);
        assert_eq!(&*find(&apps, "foot").name, "Terminal");
        assert_eq!(&*find(&apps, "org.odd.odd-app").name, "Odd app");

        let fox = find(&apps, "firefox");
        assert_eq!((fox.cpu_pct, fox.mem_bytes, fox.procs), (2.0, 25, 2));
        assert!(!fox.members[0].helper && fox.members[1].helper);
        assert_eq!(apps.iter().map(|a| a.procs).sum::<usize>(), procs.len());
    }

    #[test]
    fn paused_when_most_of_it_is_stopped() {
        let scope = format!("{APPS}app-Hyprland-firefox-2.scope");
        let mut procs: Vec<Member> = (20..23)
            .map(|pid| member(pid, 1, "firefox", &scope))
            .collect();
        procs[0].stopped = true;
        let paused = |p: &[Member]| find(&group(p, &[], &catalog(), 1), "firefox").paused;
        assert!(!paused(&procs));
        procs[1].stopped = true;
        assert!(paused(&procs));
    }

    #[test]
    fn a_loop_of_parents_ends() {
        let procs = [member(2, 3, "a", ""), member(3, 2, "b", "")];
        assert_eq!(group(&procs, &[], &catalog(), 1).len(), 1);
    }

    #[test]
    fn only_live_real_apps_can_be_chosen() {
        let scope = format!("{APPS}app-Hyprland-firefox-2.scope");
        let apps = group(
            &[
                member(20, 1, "firefox", &scope),
                member(1, 0, "systemd", ""),
            ],
            &[],
            &catalog(),
            1,
        );
        let live = Origin::default();
        let demo = Origin { demo: true, ..live };
        let rewound = Origin {
            rewound: true,
            ..live
        };
        let fox = find(&apps, "firefox");
        assert_eq!(choose(fox, live).unwrap()[0].pid, 20);
        assert_eq!(choose(fox, demo), Err(Refusal::Demo));
        assert_eq!(choose(fox, rewound), Err(Refusal::Rewound));
        assert_eq!(choose(find(&apps, SYSTEM), live), Err(Refusal::Vital));
    }

    #[test]
    fn protected_names() {
        for name in ["Hyprland", "systemd", ".Hyprland-wrapp", "qs", "eyemon"] {
            assert!(is_protected(name), "{name}");
        }
        for name in ["firefox", "foot", "bash", "steam"] {
            assert!(!is_protected(name), "{name}");
        }
    }

    fn app(id: &str, cpu: f32) -> App {
        App {
            id: id.into(),
            name: id.into(),
            icon: "".into(),
            kind: if id == SYSTEM {
                Kind::System
            } else {
                Kind::App
            },
            cpu_pct: cpu,
            mem_bytes: 0,
            procs: 1,
            closable: true,
            paused: false,
            members: Arc::from([]),
        }
    }

    #[test]
    fn the_order_follows_load_but_not_noise() {
        let mut r = Ranking::default();
        let mut sorted = |loads: &[(&str, f32)]| {
            let mut apps: Vec<App> = loads.iter().map(|(id, cpu)| app(id, *cpu)).collect();
            r.sort(&mut apps);
            apps.iter().map(|a| a.id.to_string()).collect::<Vec<_>>()
        };
        assert_eq!(
            sorted(&[("system", 90.0), ("a", 1.0), ("b", 5.0)]),
            ["b", "a", "system"]
        );
        for _ in 0..50 {
            assert_eq!(sorted(&[("system", 9.0), ("a", 5.4), ("b", 5.0)])[0], "b");
        }
        for _ in 0..50 {
            sorted(&[("a", 50.0), ("b", 5.0), ("system", 0.0)]);
        }
        assert_eq!(sorted(&[("a", 50.0), ("b", 5.0), ("c", 0.0)])[0], "a");
        let many: Vec<(String, f32)> = (0..60).map(|i| (format!("x{i}"), i as f32)).collect();
        let mut many: Vec<(&str, f32)> = many.iter().map(|(id, c)| (id.as_str(), *c)).collect();
        many.push((SYSTEM, 1.0));
        let rows = sorted(&many);
        assert_eq!(rows.len(), MAX_ROWS);
        assert_eq!((rows[0].as_str(), rows[39].as_str()), ("x59", SYSTEM));
    }
}
