//! Terminal UI: the dashboard layout.
//!
//! Wide terminals (≥ 120 columns) get the full dashboard from the spiral
//! reference; narrow ones get the eye, one-line summaries and one detail panel
//! at a time (cycled with Tab).

mod history;
pub mod panels;
pub mod widgets;
mod zen;

use eyemon_core::color::Color;
use eyemon_core::model::Level;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color as TuiColor, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Block;

use crate::app::{Detail, EyeMode, State};
use crate::eye::{self, EyeView};
use widgets::{fg, panel, render_panel};

/// Below this width the compact layout is used.
pub const WIDE: u16 = 120;

/// Converts a core color into a ratatui color.
pub fn to_tui(color: Color) -> TuiColor {
    match color {
        Color::Reset => TuiColor::Reset,
        Color::Ansi(i) => TuiColor::Indexed(i),
        Color::Rgb(c) => TuiColor::Rgb(c.r, c.g, c.b),
    }
}

pub fn draw(frame: &mut Frame<'_>, state: &mut State) {
    let area = frame.area();
    let buf = frame.buffer_mut();
    render(buf, area, state);
}

/// Draws the whole screen into `buf`; separate from [`draw`] for snapshot tests.
pub fn render(buf: &mut Buffer, area: Rect, state: &mut State) {
    state.eye_spot = None;
    render_screen(buf, area, state);
    // The terminal size completes where the eye is, for the cursor.
    if let Some(spot) = &mut state.eye_spot {
        spot.cols = area.width;
        spot.rows = area.height;
    }
}

fn render_screen(buf: &mut Buffer, area: Rect, state: &mut State) {
    let theme = &state.theme;
    ratatui::widgets::Widget::render(
        Block::new().style(Style::new().bg(to_tui(theme.bg)).fg(to_tui(theme.fg))),
        area,
        buf,
    );
    if state.wallpaper {
        if state.ui.zen {
            zen::draw(buf, area, state);
        } else {
            draw_eye(buf, area, state, false);
        }
        return;
    }
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(area);
    draw_header(buf, header, state);
    draw_footer(buf, footer, state);

    if state.ui.zen {
        zen::draw(buf, body, state);
    } else if state.ui.eye_mode == EyeMode::Full {
        draw_eye(buf, body, state, false);
    } else if area.width >= WIDE {
        wide(buf, body, state);
    } else {
        compact(buf, body, state);
    }
    if state.ui.history.is_some() {
        history::draw(buf, body, state);
    }
    if state.ui.help {
        draw_help(buf, body, state);
    }
}

/// What drives the eye in the active preset, e.g. `pupil CPU · vessels RAM · iris net`.
fn mapping_caption(state: &State, sep: &str, eq: &str) -> String {
    use eyemon_core::preset::MapSource;
    let name = |src: MapSource| match src {
        MapSource::Metric(m) => m.label(),
        MapSource::NetTotal => "net",
    };
    let m = &state.mapping;
    [
        ("pupil", m.pupil),
        ("vessels", m.redness),
        ("iris", m.iris_spin),
    ]
    .iter()
    .map(|(part, src)| format!("{part}{eq}{}", name(*src)))
    .collect::<Vec<_>>()
    .join(sep)
}

/// Keys, presets and where files live, over the dashboard.
fn draw_help(buf: &mut Buffer, area: Rect, state: &State) {
    let theme = &state.theme;
    let key = |k: &str, text: &str| {
        Line::from(vec![
            Span::styled(format!("  {k:<9}"), fg(theme.accent)),
            Span::styled(text.to_owned(), fg(theme.fg)),
        ])
    };
    let heading = |text: &str| Line::styled(text.to_owned(), fg(theme.muted));
    let mut lines = vec![
        heading("keys"),
        key("q", "quit"),
        key("e", "eye: normal → full screen → hidden"),
        key("s", "sort processes by CPU / RAM"),
        key("/", "filter processes (esc clears)"),
        key("tab", "next panel (narrow terminals)"),
        key("n", "mute / unmute desktop notifications"),
        key("1-9", "switch preset"),
        key("h", "history: ←→ move, +/- zoom, tab machine, esc close"),
        key("z", "zen: a sleepy eye that follows the music"),
        key("?", "this help (any key closes)"),
        Line::raw(""),
        heading("presets"),
    ];
    for p in &state.presets {
        let active = if p.name == state.preset.name {
            "  ← active"
        } else {
            ""
        };
        let k = p.key.map_or_else(|| "-".to_owned(), |k| k.to_string());
        lines.push(key(&k, &format!("{}{active}", p.name)));
    }
    lines.push(Line::raw(""));
    lines.push(heading("files"));
    for (label, path) in &state.files {
        lines.push(key(label, path));
    }
    lines.push(Line::raw(""));
    lines.push(heading(
        "the eye: pupil = cpu · red vessels = ram · iris spin = network",
    ));
    lines.push(heading(
        "color = worst level · it looks at the panel that is in trouble",
    ));

    let width = lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 4;
    let height = lines.len() as u16 + 2;
    let w = width.min(area.width);
    let h = height.min(area.height);
    let popup = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    );
    ratatui::widgets::Widget::render(ratatui::widgets::Clear, popup, buf);
    let block =
        panel(theme, "help", Some("eyemon".into()), false).style(Style::new().bg(to_tui(theme.bg)));
    let inner = render_panel(buf, popup, block);
    for (i, line) in lines.iter().enumerate().take(inner.height as usize) {
        buf.set_line(
            inner.x + 1,
            inner.y + i as u16,
            line,
            inner.width.saturating_sub(1),
        );
    }
}

fn wide(buf: &mut Buffer, area: Rect, state: &mut State) {
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(58), Constraint::Percentage(42)]).areas(area);

    let cores = state
        .snap
        .system
        .as_ref()
        .map_or(4, |s| s.cores.len().div_ceil(2)) as u16;
    let disks = state.snap.system.as_ref().map_or(1, |s| s.disks.len()) as u16;
    let zram = u16::from(state.snap.zram.is_some_and(|z| z.orig_bytes >= 1 << 20));
    let [cpu, gpu, mem, net, events] = Layout::vertical([
        Constraint::Min(cores + 6),
        Constraint::Length(6),
        Constraint::Length(2 + 2 + zram + disks + 2),
        Constraint::Length(8),
        Constraint::Min(5),
    ])
    .areas(left);
    panels::cpu(buf, cpu, state);
    panels::gpu(buf, gpu, state);
    panels::memory(buf, mem, state);
    panels::network(buf, net, state);
    panels::events(buf, events, state);

    // This machine plus every remote target, one row each, inside a border.
    let targets_h = 3 + state.snap.targets.len() as u16;
    if state.ui.eye_mode == EyeMode::Hidden {
        let [targets, procs] =
            Layout::vertical([Constraint::Length(targets_h), Constraint::Min(0)]).areas(right);
        panels::targets(buf, targets, state);
        panels::processes(buf, procs, state);
    } else {
        let [eye_area, targets, procs] = Layout::vertical([
            Constraint::Percentage(46),
            Constraint::Length(targets_h),
            Constraint::Min(6),
        ])
        .areas(right);
        draw_eye(buf, eye_area, state, true);
        panels::targets(buf, targets, state);
        panels::processes(buf, procs, state);
    }
}

fn compact(buf: &mut Buffer, area: Rect, state: &mut State) {
    let eye_h = if state.ui.eye_mode == EyeMode::Hidden {
        0
    } else {
        area.height * 2 / 5
    };
    let [eye_area, summary, detail] = Layout::vertical([
        Constraint::Length(eye_h),
        Constraint::Length(4),
        Constraint::Min(0),
    ])
    .areas(area);
    if eye_h > 0 {
        draw_eye(buf, eye_area, state, true);
    }
    panels::summary(buf, summary, state);
    match state.ui.detail {
        Detail::Processes => panels::processes(buf, detail, state),
        Detail::Cpu => panels::cpu(buf, detail, state),
        Detail::Gpu => panels::gpu(buf, detail, state),
        Detail::Memory => panels::memory(buf, detail, state),
        Detail::Network => panels::network(buf, detail, state),
        Detail::Events => panels::events(buf, detail, state),
        Detail::Targets => panels::targets(buf, detail, state),
    }
}

fn draw_eye(buf: &mut Buffer, area: Rect, state: &mut State, framed: bool) {
    let inner = if framed {
        let title = format!("mood · {}", state.shader.name());
        let note = level_label(state.snap.level).to_lowercase();
        let block = panel(&state.theme, &title, Some(note), false);
        let inner = render_panel(buf, area, block);
        if inner.height > 2 {
            let caption = mapping_caption(state, " · ", " ");
            let line = Line::styled(caption, fg(state.theme.muted)).centered();
            buf.set_line(inner.x, inner.bottom() - 1, &line, inner.width);
            Rect {
                height: inner.height - 1,
                ..inner
            }
        } else {
            inner
        }
    } else {
        area
    };
    state.eye_spot = Some(eye_spot(inner, state.aspect));
    let view = EyeView {
        mood: &state.mood,
        theme: &state.theme,
        aspect: state.aspect,
        t: state.t,
        half_blocks: state.half_blocks,
    };
    eye::render(buf, inner, state.shader.as_mut(), &view);
}

/// Where an eye drawn in `area` is, in cells (the terminal size is filled in later).
pub fn eye_spot(area: Rect, aspect: f32) -> crate::cursor::EyeSpot {
    crate::cursor::EyeSpot {
        cx: f32::from(area.x) + f32::from(area.width) / 2.0,
        cy: f32::from(area.y) + f32::from(area.height) / 2.0,
        radius: eye::Placement::new(area, aspect).radius(),
        cols: 0,
        rows: 0,
    }
}

fn draw_header(buf: &mut Buffer, area: Rect, state: &State) {
    let theme = &state.theme;
    let left = Line::from(vec![
        Span::styled(
            " eyemon ",
            Style::new()
                .fg(to_tui(theme.fg))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(
                "{} · preset {} · theme {}",
                state.host, state.preset.name, theme.name
            ),
            fg(theme.muted),
        ),
    ]);
    buf.set_line(area.x, area.y, &left, area.width);

    let clock = &state.clock;
    let level = state.snap.level;
    let mut flags = Vec::new();
    if state.game {
        flags.push("fullscreen");
    } else if state.eco {
        flags.push("eco");
    }
    if !state.notify.load(std::sync::atomic::Ordering::Relaxed) {
        flags.push("muted");
    }
    let flags = if flags.is_empty() {
        String::new()
    } else {
        format!("{}  ", flags.join(" · "))
    };
    let right = Line::from(vec![
        Span::styled(flags, fg(theme.muted)),
        Span::styled(format!("● {}", level_label(level)), fg(theme.status(level))),
        Span::styled(format!("  {clock} "), fg(theme.muted)),
    ]);
    let width = right.width() as u16;
    if area.width > width + 2 {
        buf.set_line(area.right() - width, area.y, &right, width);
    }
}

fn draw_footer(buf: &mut Buffer, area: Rect, state: &State) {
    let theme = &state.theme;
    let key = fg(theme.accent);
    let label = fg(theme.muted);
    let mut spans = Vec::new();
    let mut add = |k: &str, l: &str| {
        spans.push(Span::styled(format!(" {k}"), key));
        spans.push(Span::styled(format!(" {l}  "), label));
    };
    if state.ui.zen {
        add("z", "leave zen");
        add("q", "quit");
        add(
            "n",
            if state.notify.load(std::sync::atomic::Ordering::Relaxed) {
                "mute"
            } else {
                "unmute"
            },
        );
    } else if state.ui.history.is_some() {
        add("←→", "move");
        add("+-", "zoom");
        add("end", "now");
        add("tab", "machine");
        add("esc", "back");
    } else if state.ui.editing_filter {
        add("enter", "keep filter");
        add("esc", "clear filter");
    } else {
        add("q", "quit");
        add("e", "eye");
        add("s", "sort");
        add("/", "filter");
        add("?", "help");
        add("1-9", "preset");
        add(
            "n",
            if state.notify.load(std::sync::atomic::Ordering::Relaxed) {
                "mute"
            } else {
                "unmute"
            },
        );
        if area.width < WIDE {
            add("tab", "panel");
        }
        add("h", "history");
    }
    buf.set_line(area.x, area.y, &Line::from(spans), area.width);
}

fn level_label(level: Level) -> &'static str {
    match level {
        Level::Calm => "CALM",
        Level::Alert => "ALERT",
        Level::Critical => "CRITICAL",
        Level::Down => "DOWN",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use eyemon_core::mood::Mood;
    use eyemon_core::reading::{
        DiskInfo, GpuReading, GpuStats, ProcInfo, Reading, SensorReading, SourceId, SourceMsg,
        SystemReading, ZramReading,
    };
    use eyemon_core::state::StateEngine;
    use eyemon_core::theme::Theme;

    use crate::app::Ui;
    use crate::eye::ProtoEye;

    const SOLITUDE: &str = include_str!("../../../../tests/fixtures/themes/solitude.toml");
    const GIB: u64 = 1 << 30;

    fn proc(pid: u32, name: &str, cpu: f32, mem_gib: f32) -> ProcInfo {
        ProcInfo {
            pid,
            user: "demo".into(),
            cpu_pct: cpu,
            mem_bytes: (mem_gib * GIB as f32) as u64,
            mem_pct: mem_gib / 16.0 * 100.0,
            name: name.into(),
            cmd: format!("/usr/bin/{name} --flag"),
        }
    }

    /// A machine with a fixed, deterministic history.
    fn fixture() -> State {
        let t = Instant::now();
        let mut e = StateEngine::new(120, &eyemon_core::preset::Preset::default_preset());
        for id in SourceId::ALL {
            e.register(id, Duration::from_secs(1));
        }
        let msg = |source, reading| SourceMsg::Sample {
            source,
            at: t,
            reading,
        };
        for i in 0..120 {
            let wave = (i as f32 * 0.2).sin() * 0.5 + 0.5;
            e.on_msg(msg(
                SourceId::System,
                Reading::System(SystemReading {
                    cpu_pct: 20.0 + 60.0 * wave,
                    cores: (0..12).map(|c| (c * 8) as f32).collect(),
                    freq_mhz: 3400,
                    load: [1.12, 0.98, 0.85],
                    uptime_s: 12 * 86_400 + 4 * 3600,
                    ram_total: 16 * GIB,
                    ram_used: 9 * GIB,
                    swap_total: 4 * GIB,
                    swap_used: GIB / 5,
                    net_rx_bps: 40e6 * f64::from(wave),
                    net_tx_bps: 6e6,
                    net_iface: "wlp4s0".into(),
                    disks: vec![
                        DiskInfo {
                            mount: "/".into(),
                            total: 476 * GIB,
                            used: 112 * GIB,
                        },
                        DiskInfo {
                            mount: "/data".into(),
                            total: 476 * GIB,
                            used: 290 * GIB,
                        },
                    ],
                    disk_read_bps: 18e6,
                    disk_write_bps: 2e6,
                }),
            ));
            e.on_msg(msg(
                SourceId::Gpu,
                Reading::Gpu(GpuReading::Active(GpuStats {
                    name: "NVIDIA GeForce RTX 3060 Laptop GPU".into(),
                    util_pct: 70.0 * wave,
                    vram_used: 3 * GIB,
                    vram_total: 6 * GIB,
                    temp_c: 71.0,
                    power_w: 80.0,
                    power_limit_w: Some(115.0),
                    clock_mhz: Some(1700),
                    processes: 4,
                })),
            ));
        }
        e.on_msg(msg(
            SourceId::Sensors,
            Reading::Sensors(SensorReading {
                cpu_temp: Some(88.0),
                nvme_temp: Some(41.0),
                fans: vec![("Fan 1".into(), 4100), ("Fan 2".into(), 4300)],
            }),
        ));
        e.on_msg(msg(
            SourceId::Zram,
            Reading::Zram(ZramReading {
                orig_bytes: 2 * GIB,
                mem_used: GIB / 2,
                ..Default::default()
            }),
        ));
        e.on_msg(msg(
            SourceId::Processes,
            Reading::Processes(Arc::from(vec![
                proc(2184, "game", 312.0, 5.5),
                proc(1247, "Hyprland", 6.8, 0.3),
                proc(3021, "firefox", 4.1, 2.1),
            ])),
        ));
        State {
            preset: eyemon_core::preset::Preset::default_preset(),
            mapping: eyemon_core::preset::Preset::default_preset()
                .resolved_mapping()
                .unwrap(),
            presets: Vec::new(),
            notify: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            eco: false,
            game: false,
            wallpaper: false,
            cursor: None,
            eye_spot: None,
            generation: 0,
            files: vec![("config", "~/.config/eyemon/config.toml".into())],
            history_file: None,
            zen: crate::zen::Scene::default(),
            zen_audio: false,
            audio: None,
            theme: Theme::from_omarchy_toml("solitude", SOLITUDE).unwrap(),
            shader: Box::new(ProtoEye::new()),
            mood: Mood::new(1),
            snap: Arc::new(e.snapshot(t)),
            ui: Ui::default(),
            aspect: 2.0,
            half_blocks: false,
            t: 1.0,
            host: "testbox".into(),
            clock: "12:00:00".into(),
        }
    }

    fn screen(width: u16, height: u16, state: &mut State) -> String {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        render(&mut buf, area, state);
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn wide_200x55() {
        insta::assert_snapshot!(screen(200, 55, &mut fixture()));
    }

    #[test]
    fn wide_120x40() {
        insta::assert_snapshot!(screen(120, 40, &mut fixture()));
    }

    #[test]
    fn targets_panel() {
        use eyemon_core::preset::Preset;
        use eyemon_core::reading::{DiskInfo, SourceMsg, SystemReading};
        use eyemon_core::state::StateEngine;
        use eyemon_core::target::{CheckResult, HostReading, Target, TargetUpdate};
        use std::time::{Duration, Instant};

        let p = Preset::default_preset();
        let mut e = StateEngine::new(10, &p);
        let t = Instant::now();
        let sec = Duration::from_secs(5);
        let web = e.add_target(Target::host("web-1", sec, &p));
        let api = e.add_target(Target::check("api", sec, 1000, &p));
        e.add_target(Target::host("nas", sec, &p));
        let gib = 1u64 << 30;
        for i in 0..2 {
            e.on_msg(SourceMsg::Target {
                index: web,
                at: t + sec * i,
                update: TargetUpdate::Host(Ok(HostReading {
                    system: SystemReading {
                        cpu_pct: 22.0,
                        ram_total: 8 * gib,
                        ram_used: 4 * gib,
                        disks: vec![DiskInfo {
                            mount: "/".into(),
                            total: 100,
                            used: 61,
                        }],
                        net_rx_bps: 2.4e6,
                        net_tx_bps: 0.8e6,
                        uptime_s: 41 * 86_400,
                        ..SystemReading::default()
                    },
                    has_rates: i == 1,
                    ..HostReading::default()
                })),
            });
        }
        for _ in 0..3 {
            e.on_msg(SourceMsg::Target {
                index: api,
                at: t,
                update: TargetUpdate::Check(CheckResult {
                    ok: false,
                    status: Some(502),
                    latency_ms: 30.0,
                    error: Some("HTTP 502".into()),
                }),
            });
        }
        let mut state = fixture();
        state.snap = Arc::new(e.snapshot(t));
        let area = Rect::new(0, 0, 100, 6);
        let mut buf = Buffer::empty(area);
        panels::targets(&mut buf, area, &state);
        let text = (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n");
        insta::assert_snapshot!(text);
    }

    #[test]
    fn compact_80x24() {
        insta::assert_snapshot!(screen(80, 24, &mut fixture()));
    }

    #[test]
    fn filter_and_sort_apply_to_processes() {
        let mut state = fixture();
        state.ui.sort = crate::app::ProcSort::Mem;
        state.ui.filter = "fire".into();
        let text = screen(200, 55, &mut state);
        assert!(text.contains("by RAM · /fire"));
        assert!(text.contains("/usr/bin/firefox"));
        assert!(!text.contains("/usr/bin/game"));
    }

    #[test]
    fn tiny_terminals_do_not_panic() {
        for (w, h) in [(1, 1), (10, 3), (30, 8), (119, 12), (121, 9)] {
            screen(w, h, &mut fixture());
        }
    }

    #[test]
    fn help_overlay() {
        let mut state = fixture();
        state.presets = eyemon_core::preset::BUILT_IN
            .iter()
            .map(|(n, _)| eyemon_core::preset::Preset::built_in(n).unwrap())
            .collect();
        state.ui.help = true;
        insta::assert_snapshot!("help_120x40", screen(120, 40, &mut state));
    }

    /// Times depend on the local time zone, so this checks content, not a snapshot.
    #[test]
    fn history_screen() {
        use crate::app::{HistoryData, HistoryView};
        use crate::history::{Point, StoredEvent};
        let end = 1_765_500_000 - 1_765_500_000 % 3600;
        let mut points = Vec::new();
        for i in 0..60 {
            let minute = end - 3600 + i * 60;
            let cpu = if (30..35).contains(&i) { 97.0 } else { 20.0 };
            points.push(Point {
                minute,
                target: String::new(),
                metric: "cpu_total".into(),
                avg: cpu,
                max: cpu,
            });
            points.push(Point {
                minute,
                target: "vps".into(),
                metric: "up".into(),
                avg: 1.0,
                max: 1.0,
            });
        }
        let events = vec![StoredEvent {
            at_ms: (end - 1700) * 1000,
            severity: "ERROR".into(),
            target: String::new(),
            subject: "cpu_total".into(),
            text: "97% for 3m → critical".into(),
        }];
        let mut state = fixture();
        state.ui.history = Some(HistoryView {
            end: Some(end),
            span: 0,
            target: 0,
            data: Some(Arc::new(HistoryData {
                points,
                events,
                targets: vec![String::new(), "vps".into()],
                error: None,
            })),
            loaded_at: end,
        });
        let text = screen(120, 40, &mut state);
        assert!(text.contains("history"), "{text}");
        assert!(text.contains("CPU"), "{text}");
        assert!(text.contains("97.0%"), "worst value: {text}");
        assert!(text.contains("█"), "the spike: {text}");
        assert!(text.contains("events (1)"), "{text}");
        assert!(text.contains("97% for 3m → critical"), "{text}");
        assert!(text.contains("esc back"), "footer: {text}");

        state.ui.history.as_mut().unwrap().target = 1;
        let text = screen(120, 40, &mut state);
        assert!(text.contains("vps ·"), "{text}");
        assert!(text.contains("100%"), "{text}");
        assert!(text.contains("events (0)"), "{text}");
        for (w, h) in [(20, 5), (60, 10), (200, 55)] {
            screen(w, h, &mut state);
        }
    }

    #[test]
    fn the_drawn_eye_is_recorded_for_the_cursor() {
        let mut state = fixture();
        screen(120, 40, &mut state);
        let spot = state.eye_spot.expect("the dashboard draws the eye");
        assert_eq!((spot.cols, spot.rows), (120, 40));
        // The mood panel is on the right in the wide layout.
        assert!(spot.cx > 60.0 && spot.radius > 1.0, "{spot:?}");
        state.ui.eye_mode = EyeMode::Hidden;
        screen(120, 40, &mut state);
        assert_eq!(state.eye_spot, None);
        state.ui.zen = true;
        screen(120, 40, &mut state);
        let spot = state.eye_spot.expect("zen draws the eye");
        assert!((spot.cx - 60.0).abs() < 1.0, "{spot:?}");
    }

    #[test]
    fn wallpaper_is_only_the_eye() {
        let mut state = fixture();
        state.wallpaper = true;
        state.ui.eye_mode = EyeMode::Full;
        let text = screen(120, 40, &mut state);
        assert!(!text.contains("eyemon testbox"), "no header: {text}");
        assert!(!text.contains("q quit"), "no footer: {text}");
        assert!(
            text.chars().filter(|c| *c == '@').count() > 20,
            "the eye: {text}"
        );
        state.ui.zen = true;
        let text = screen(120, 40, &mut state);
        assert!(!text.contains("zen ·"), "no caption: {text}");
    }

    #[test]
    fn zen_scene() {
        let mut state = fixture();
        state.ui.zen = true;
        state.zen.update(
            Some(&eyemon_sources::audio::AudioFrame {
                bass: 0.8,
                mid: 0.6,
                high: 0.4,
                beats: 1,
                beat: 0.9,
                spectrum: (0..64).map(|i| 1.0 - i as f32 / 64.0).collect(),
                source: "system audio (pw-record)".into(),
                error: None,
            }),
            0.0,
            0.5,
        );
        assert_eq!(state.zen.ripples.len(), 1);
        let text = screen(120, 40, &mut state);
        assert!(text.contains("zen · system audio (pw-record)"), "{text}");
        assert!(text.contains("z leave zen"), "{text}");
        let bottom = text.lines().rev().nth(1).unwrap();
        assert!(bottom.starts_with('█'), "spectrum: {bottom}");
        // The aurora lights the sky above the eye.
        let sky: usize = text
            .lines()
            .skip(2)
            .take(8)
            .map(|l| l.chars().filter(|c| *c != ' ').count())
            .sum();
        assert!(sky > 50, "{text}");

        state.zen.silent_reason = Some("no recorder (pw-record: not found)".into());
        let text = screen(120, 40, &mut state);
        assert!(text.contains("zen · silence: no recorder"), "{text}");
        for (w, h) in [(1, 1), (10, 3), (30, 8), (200, 55)] {
            screen(w, h, &mut state);
        }
    }

    /// The performance budget (PLAN.md, 10): a full 200×55 frame in < 4 ms.
    /// Debug builds are ~10× slower, so they get a looser bound.
    #[test]
    fn frame_budget() {
        let mut state = fixture();
        let area = Rect::new(0, 0, 200, 55);
        let mut buf = Buffer::empty(area);
        let frames = 60;
        let start = std::time::Instant::now();
        for i in 0..frames {
            state.t = f64::from(i) / 30.0;
            render(&mut buf, area, &mut state);
        }
        let per_frame = start.elapsed() / frames;
        let budget = if cfg!(debug_assertions) { 40 } else { 4 };
        eprintln!("frame: {per_frame:?}");
        assert!(per_frame.as_millis() < budget, "{per_frame:?} per frame");
    }
}
