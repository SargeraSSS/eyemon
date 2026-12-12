//! The panels of the dashboard. Each one draws itself into a given area.

use std::time::SystemTime;

use eyemon_core::color::Color;
use eyemon_core::detect::fmt_value;
use eyemon_core::health::Health;
use eyemon_core::model::{Level, MetricId, Severity};
use eyemon_core::reading::{GpuReading, SourceId};
use eyemon_core::target::{TargetKind, TargetStatus};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};

use super::widgets::{
    Fact, area_chart, bar, bytes, facts, fg, gib, panel, rate, render_panel, uptime,
};
use crate::app::{ProcSort, State};

/// Note for a source that is not delivering, or `None` if it is fine.
fn health_note(state: &State, source: SourceId) -> Option<String> {
    match state.snap.health(source) {
        Health::Ok => None,
        Health::Starting => Some("starting…".into()),
        Health::Stale { silent_for } => Some(format!("stale {}s", silent_for.as_secs())),
        Health::Dead { .. } => Some("no data".into()),
        Health::Unavailable { reason } => Some(reason),
        Health::Failing { error } => Some(format!("error: {error}")),
    }
}

fn dim(state: &State, source: SourceId) -> bool {
    !state.snap.health(source).is_ok()
}

pub fn cpu(buf: &mut Buffer, area: Rect, state: &State) {
    let theme = &state.theme;
    let snap = &state.snap;
    let Some(sys) = &snap.system else {
        render_panel(
            buf,
            area,
            panel(theme, "cpu", health_note(state, SourceId::System), true),
        );
        return;
    };
    let note = health_note(state, SourceId::System).unwrap_or_else(|| {
        format!(
            "{} threads · {:.1} GHz",
            sys.cores.len(),
            f64::from(sys.freq_mhz) / 1000.0
        )
    });
    let inner = render_panel(
        buf,
        area,
        panel(theme, "cpu", Some(note), dim(state, SourceId::System)),
    );
    if inner.height < 2 {
        return;
    }

    let mut items = vec![Fact::new(
        "load",
        format!("{:.2} {:.2} {:.2}", sys.load[0], sys.load[1], sys.load[2]),
    )];
    if let Some(t) = snap.sensors.as_ref().and_then(|s| s.cpu_temp) {
        items.push(Fact::new("", format!("{t:.0}°C")).color(level_color(state, MetricId::CpuTemp)));
    }
    if let Some(s) = &snap.sensors
        && !s.fans.is_empty()
    {
        let rpm: Vec<String> = s.fans.iter().map(|(_, r)| r.to_string()).collect();
        items.push(Fact::new("fans", format!("{} rpm", rpm.join("/"))));
    }
    items.push(Fact::new("up", uptime(sys.uptime_s)));
    let lead = (format!("{:.0}%", sys.cpu_pct), theme.fg);
    buf.set_line(
        inner.x,
        inner.y,
        &facts(theme, Some(lead), &items),
        inner.width,
    );

    // Per-core bars in two columns under the chart.
    let core_rows = sys.cores.len().div_ceil(2) as u16;
    let room = inner.height.saturating_sub(1);
    let (chart_h, core_rows) = if room > core_rows + 2 {
        (room - core_rows, core_rows)
    } else {
        (room, 0)
    };
    let chart = Rect::new(inner.x, inner.y + 1, inner.width, chart_h);
    area_chart(
        buf,
        chart,
        snap.history(MetricId::CpuTotal),
        100.0,
        theme.accent,
        theme,
    );

    if core_rows > 0 {
        let cores_area = Rect::new(inner.x, chart.bottom(), inner.width, core_rows);
        let [left, right] =
            Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
                .spacing(2)
                .areas(cores_area);
        for (i, usage) in sys.cores.iter().enumerate() {
            let col = if i % 2 == 0 { left } else { right };
            let row = Rect::new(col.x, col.y + (i / 2) as u16, col.width, 1);
            bar(
                buf,
                row,
                &format!("C{i}"),
                4,
                usage / 100.0,
                &format!("{usage:>3.0}%"),
                theme.accent,
                theme,
            );
        }
    }
}

pub fn gpu(buf: &mut Buffer, area: Rect, state: &State) {
    let theme = &state.theme;
    let note = health_note(state, SourceId::Gpu);
    let stats = match &state.snap.gpu {
        Some(GpuReading::Active(s)) => s,
        other => {
            let text = match other {
                Some(GpuReading::Asleep) => "asleep · not polled, to keep it asleep".to_owned(),
                Some(GpuReading::Idle) => {
                    "idle · not polled for a while, so it can fall asleep".to_owned()
                }
                _ => match state.snap.health(SourceId::Gpu) {
                    Health::Starting => "waiting for the first sample…".to_owned(),
                    Health::Unavailable { reason } => {
                        format!("no data: {reason} (only NVIDIA GPUs are supported for now)")
                    }
                    Health::Failing { error } => format!("NVML error: {error}"),
                    _ => "no data".to_owned(),
                },
            };
            let note = note.filter(|_| other.is_some());
            let inner = render_panel(buf, area, panel(theme, "gpu", note, true));
            buf.set_line(
                inner.x,
                inner.y,
                &Line::styled(text, fg(theme.muted)),
                inner.width,
            );
            return;
        }
    };
    let short_name = stats
        .name
        .trim_start_matches("NVIDIA ")
        .trim_start_matches("GeForce ")
        .to_owned();
    let inner = render_panel(
        buf,
        area,
        panel(
            theme,
            "gpu",
            Some(note.unwrap_or(short_name)),
            dim(state, SourceId::Gpu),
        ),
    );
    if inner.height == 0 {
        return;
    }
    let power = match stats.power_limit_w {
        Some(limit) => format!("{:.0} / {limit:.0} W", stats.power_w),
        None => format!("{:.0} W", stats.power_w),
    };
    let mut items = vec![
        Fact::new(
            "vram",
            format!("{} / {}", gib(stats.vram_used), gib(stats.vram_total)),
        )
        .color(level_color(state, MetricId::VramPct)),
        Fact::new("", format!("{:.0}°C", stats.temp_c))
            .color(level_color(state, MetricId::GpuTemp)),
        Fact::new("", power),
    ];
    if let Some(mhz) = stats.clock_mhz {
        items.push(Fact::new("", format!("{mhz} MHz")));
    }
    let lead = (format!("{:.0}%", stats.util_pct), theme.fg);
    buf.set_line(
        inner.x,
        inner.y,
        &facts(theme, Some(lead), &items),
        inner.width,
    );
    let chart = Rect::new(
        inner.x,
        inner.y + 1,
        inner.width,
        inner.height.saturating_sub(1),
    );
    area_chart(
        buf,
        chart,
        state.snap.history(MetricId::GpuUtil),
        100.0,
        theme.accent,
        theme,
    );
}

pub fn memory(buf: &mut Buffer, area: Rect, state: &State) {
    let theme = &state.theme;
    let snap = &state.snap;
    let inner = render_panel(
        buf,
        area,
        panel(
            theme,
            "memory and disks",
            health_note(state, SourceId::System),
            dim(state, SourceId::System),
        ),
    );
    let Some(sys) = &snap.system else { return };
    let mut rows: Vec<(String, f32, String, Option<Color>)> = vec![
        (
            "RAM".into(),
            sys.ram_pct() / 100.0,
            format!("{} / {}", gib(sys.ram_used), gib(sys.ram_total)),
            level_color(state, MetricId::RamPct),
        ),
        (
            "swap".into(),
            sys.swap_pct() / 100.0,
            format!("{} / {}", gib(sys.swap_used), gib(sys.swap_total)),
            level_color(state, MetricId::SwapPct),
        ),
    ];
    if let Some(z) = snap.zram
        && z.orig_bytes >= 1 << 20
    {
        let ratio = z.ratio();
        rows.push((
            "zram".into(),
            0.0,
            format!(
                "{} → {} ({ratio:.1}×)",
                bytes(z.orig_bytes),
                bytes(z.mem_used)
            ),
            None,
        ));
    }
    let fullest = sys
        .disks
        .iter()
        .map(|d| d.used_pct())
        .fold(0.0_f32, f32::max);
    for d in &sys.disks {
        // The disk rule watches the fullest disk; only that one gets its color.
        let color = (d.used_pct() >= fullest)
            .then(|| level_color(state, MetricId::DiskFullest))
            .flatten();
        rows.push((
            d.mount.clone(),
            d.used_pct() / 100.0,
            format!("{} / {}", gib(d.used), gib(d.total)),
            color,
        ));
    }
    let label_w = rows
        .iter()
        .map(|r| r.0.chars().count())
        .max()
        .unwrap_or(4)
        .clamp(4, 14) as u16
        + 1;
    let value_w = rows.iter().map(|r| r.2.chars().count()).max().unwrap_or(0);
    let mut y = inner.y;
    for (label, frac, value, color) in &rows {
        if y >= inner.bottom() {
            return;
        }
        bar(
            buf,
            Rect::new(inner.x, y, inner.width, 1),
            label,
            label_w,
            *frac,
            &format!("{value:>value_w$}"),
            color.unwrap_or(theme.accent),
            theme,
        );
        y += 1;
    }
    if y < inner.bottom() {
        // Leave a blank line before the IO facts when there is room.
        let io_y = if y + 1 < inner.bottom() { y + 1 } else { y };
        let mut items = vec![
            Fact::new("read", rate(sys.disk_read_bps)),
            Fact::new("write", rate(sys.disk_write_bps)),
        ];
        if let Some(z) = snap.zram
            && z.swap_in_bps + z.swap_out_bps > 0.0
        {
            items.push(
                Fact::new("swapping", rate(z.swap_in_bps + z.swap_out_bps))
                    .color(level_color(state, MetricId::SwapRate)),
            );
        }
        if let Some(t) = snap.sensors.as_ref().and_then(|s| s.nvme_temp) {
            items.push(Fact::new("nvme", format!("{t:.0}°C")));
        }
        buf.set_line(inner.x, io_y, &facts(theme, None, &items), inner.width);
    }
}

pub fn network(buf: &mut Buffer, area: Rect, state: &State) {
    let theme = &state.theme;
    let snap = &state.snap;
    let iface = snap
        .system
        .as_ref()
        .map(|s| s.net_iface.clone())
        .filter(|s| !s.is_empty());
    let inner = render_panel(
        buf,
        area,
        panel(
            theme,
            "network",
            health_note(state, SourceId::System).or(iface),
            dim(state, SourceId::System),
        ),
    );
    let Some(sys) = &snap.system else { return };
    if inner.height == 0 {
        return;
    }
    let peak = |m: MetricId| snap.history(m).iter().copied().fold(0.0_f32, f32::max);
    let items = vec![
        Fact::new("↓", rate(sys.net_rx_bps)),
        Fact::new("↑", rate(sys.net_tx_bps)),
        Fact::new("peak ↓", rate(f64::from(peak(MetricId::NetRx)))),
        Fact::new("peak ↑", rate(f64::from(peak(MetricId::NetTx)))),
    ];
    buf.set_line(inner.x, inner.y, &facts(theme, None, &items), inner.width);
    let rest = Rect::new(
        inner.x,
        inner.y + 1,
        inner.width,
        inner.height.saturating_sub(1),
    );
    let [rx, tx] =
        Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(rest);
    let scale = snap.net_scale_bps as f32;
    area_chart(
        buf,
        rx,
        snap.history(MetricId::NetRx),
        scale,
        theme.accent,
        theme,
    );
    area_chart(
        buf,
        tx,
        snap.history(MetricId::NetTx),
        scale,
        theme.status[0],
        theme,
    );
}

pub fn events(buf: &mut Buffer, area: Rect, state: &State) {
    let theme = &state.theme;
    let inner = render_panel(buf, area, panel(theme, "events", None, false));
    let events = &state.snap.events;
    if events.is_empty() {
        buf.set_line(
            inner.x,
            inner.y,
            &Line::styled("nothing happened yet", fg(theme.muted)),
            inner.width,
        );
        return;
    }
    let n = (inner.height as usize).min(events.len());
    for (row, e) in events[events.len() - n..].iter().enumerate() {
        let color = match e.severity {
            Severity::Info => theme.accent,
            Severity::Warn => theme.status[1],
            Severity::Error => theme.status[2],
        };
        let line = Line::from(vec![
            Span::styled(format!("{}  ", clock(e.at)), fg(theme.muted)),
            Span::styled(format!("{:<5} ", e.severity.label()), fg(color)),
            Span::styled(format!("{:<12} ", e.subject), fg(theme.fg)),
            Span::styled(e.text.clone(), fg(theme.muted)),
        ]);
        buf.set_line(inner.x, inner.y + row as u16, &line, inner.width);
    }
}

/// One line per watched machine: this one first, then every remote target,
/// each with its level and why.
pub fn targets(buf: &mut Buffer, area: Rect, state: &State) {
    let theme = &state.theme;
    let snap = &state.snap;
    let total = 1 + snap.targets.len();
    let down = snap
        .targets
        .iter()
        .filter(|t| t.level == Level::Down)
        .count();
    let note = match (total, down) {
        (1, _) => "1 machine".to_owned(),
        (n, 0) => format!("{n} watched"),
        (n, d) => format!("{n} watched · {d} down"),
    };
    let inner = render_panel(buf, area, panel(theme, "targets", Some(note), false));
    if inner.height == 0 {
        return;
    }
    let name_w = snap
        .targets
        .iter()
        .map(|t| t.name.chars().count())
        .chain([state.host.chars().count()])
        .max()
        .unwrap_or(8)
        .clamp(10, 18)
        + 2;

    let level = snap.local_level();
    let reason = match snap.worst.and_then(|m| snap.status.get(&m).map(|s| (m, s))) {
        Some((m, s)) => format!("{} {}", m.label(), fmt_value(m, s.value)),
        None => match snap.status.values().filter(|s| s.anomalous).count() {
            0 => "all within thresholds".to_owned(),
            n => format!("{n} unusual metric{}", if n == 1 { "" } else { "s" }),
        },
    };
    let row = |name: &str, dot: Color, label: (String, Color), text: Span<'static>| {
        Line::from(vec![
            Span::styled("● ", fg(dot)),
            Span::styled(format!("{name:<name_w$}"), fg(theme.fg)),
            Span::styled(format!("{:<9}", label.0), fg(label.1)),
            text,
        ])
    };
    let line = row(
        &state.host,
        theme.status(level),
        (level.to_string(), theme.status(level)),
        Span::styled(reason, fg(theme.muted)),
    );
    buf.set_line(inner.x, inner.y, &line, inner.width);

    for (i, t) in snap.targets.iter().enumerate() {
        let y = inner.y + 1 + i as u16;
        if y >= inner.bottom() {
            break;
        }
        let spark_w: usize = if inner.width >= 60 { 12 } else { 0 };
        let text_w = (inner.width as usize).saturating_sub(2 + name_w + 9 + spark_w + 1);
        let waiting = t.waiting && t.level != Level::Down;
        let (dot, text, text_color) = if waiting {
            (theme.muted, t.reason.clone(), theme.muted)
        } else if t.level == Level::Calm {
            (theme.status(Level::Calm), target_summary(t), theme.muted)
        } else {
            // How long it has been like this, once that is worth saying.
            let since = t
                .since
                .map(|s| s.elapsed())
                .filter(|d| d.as_secs() >= 60)
                .map(|d| format!(" · {}", short_duration(d)))
                .unwrap_or_default();
            (
                theme.status(t.level),
                format!("{}{since}", t.reason),
                theme.status(t.level),
            )
        };
        let text: String = text.chars().take(text_w).collect();
        let label = if waiting {
            ("—".to_owned(), theme.muted)
        } else {
            (t.level.to_string(), theme.status(t.level))
        };
        let mut line = row(
            &t.name,
            dot,
            label,
            Span::styled(format!("{text:<text_w$} "), fg(text_color)),
        );
        if spark_w > 0 {
            let max = match t.kind {
                TargetKind::Host => 100.0,
                TargetKind::Check { slow_ms } => {
                    t.history.iter().copied().fold(slow_ms as f32, f32::max)
                }
            };
            let spark = super::widgets::sparkline(&t.history, spark_w, max);
            line.spans
                .push(Span::styled(format!("{spark:>spark_w$}"), fg(theme.accent)));
        }
        buf.set_line(inner.x, y, &line, inner.width);
    }
}

/// The numbers of a calm target in one line.
fn target_summary(t: &TargetStatus) -> String {
    match (&t.host, &t.check) {
        (Some(h), _) => {
            let s = &h.system;
            let disk = s
                .disks
                .iter()
                .map(|d| d.used_pct())
                .reduce(f32::max)
                .map(|p| format!(" · disk {p:.0}%"))
                .unwrap_or_default();
            let cpu = if h.has_rates {
                format!("cpu {:.0}% · ", s.cpu_pct)
            } else {
                String::new()
            };
            // The agent also says who is busiest; node_exporter cannot.
            let top = h
                .processes
                .iter()
                .max_by(|a, b| a.cpu_pct.total_cmp(&b.cpu_pct))
                .filter(|p| p.cpu_pct >= 1.0)
                .map(|p| format!(" · top {} {:.0}%", p.name, p.cpu_pct))
                .unwrap_or_default();
            format!(
                "{cpu}ram {:.0}%{disk}{top} · ↓{} ↑{} · up {}",
                s.ram_pct(),
                rate(s.net_rx_bps),
                rate(s.net_tx_bps),
                uptime(s.uptime_s)
            )
        }
        (None, Some(c)) => {
            let err = if c.err_pct > 0.0 {
                format!(" · {:.0}% failed", c.err_pct)
            } else {
                String::new()
            };
            format!("{}{err}", t.reason)
        }
        (None, None) => t.reason.clone(),
    }
}

/// `45s`, `12m`, `3h`.
fn short_duration(d: std::time::Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        _ => format!("{}h", s / 3600),
    }
}

/// The status color of a metric that is not calm.
fn level_color(state: &State, metric: MetricId) -> Option<Color> {
    match state.snap.level_of(metric) {
        Level::Calm => None,
        level => Some(state.theme.status(level)),
    }
}

pub fn processes(buf: &mut Buffer, area: Rect, state: &State) {
    let theme = &state.theme;
    let ui = &state.ui;
    let by = match ui.sort {
        ProcSort::Cpu => "by CPU",
        ProcSort::Mem => "by RAM",
    };
    let note = if ui.editing_filter || !ui.filter.is_empty() {
        format!(
            "{by} · /{}{}",
            ui.filter,
            if ui.editing_filter { "▏" } else { "" }
        )
    } else {
        by.to_owned()
    };
    let inner = render_panel(
        buf,
        area,
        panel(
            theme,
            "processes",
            Some(note),
            dim(state, SourceId::Processes),
        ),
    );
    if inner.height == 0 {
        return;
    }
    let needle = ui.filter.to_lowercase();
    let mut list: Vec<_> = state
        .snap
        .procs
        .iter()
        .filter(|p| {
            needle.is_empty()
                || p.cmd.to_lowercase().contains(&needle)
                || p.name.to_lowercase().contains(&needle)
        })
        .collect();
    if ui.sort == ProcSort::Mem {
        list.sort_by_key(|p| std::cmp::Reverse(p.mem_bytes));
    }
    let header = Line::styled(
        format!(
            "{:>7} {:<10} {:>6} {:>6}  COMMAND",
            "PID", "USER", "CPU%", "MEM%"
        ),
        fg(theme.muted),
    );
    buf.set_line(inner.x, inner.y, &header, inner.width);
    for (row, p) in list
        .iter()
        .take(inner.height.saturating_sub(1) as usize)
        .enumerate()
    {
        let hot = p.cpu_pct >= 50.0 || p.mem_pct >= 20.0;
        let user: String = p.user.chars().take(10).collect();
        let line = Line::from(vec![
            Span::styled(format!("{:>7} {:<10} ", p.pid, user), fg(theme.muted)),
            Span::styled(
                format!("{:>6.1} {:>6.1}  ", p.cpu_pct, p.mem_pct),
                fg(if hot { theme.accent } else { theme.fg }),
            ),
            Span::styled(p.cmd.clone(), fg(theme.fg)),
        ]);
        buf.set_line(inner.x, inner.y + 1 + row as u16, &line, inner.width);
    }
}

/// One-line summaries for the compact layout.
pub fn summary(buf: &mut Buffer, area: Rect, state: &State) {
    let theme = &state.theme;
    let snap = &state.snap;
    let gpu = match &snap.gpu {
        Some(GpuReading::Active(s)) => format!("{:.0}% {:.0}°C", s.util_pct, s.temp_c),
        Some(GpuReading::Asleep) => "asleep".into(),
        Some(GpuReading::Idle) => "idle".into(),
        None => "n/a".into(),
    };
    let temp = snap
        .value(MetricId::CpuTemp)
        .map(|t| format!(" {t:.0}°C"))
        .unwrap_or_default();
    let rows: [(&str, MetricId, f32, String); 4] = [
        (
            "CPU",
            MetricId::CpuTotal,
            100.0,
            format!(
                "{:.0}%{temp}",
                snap.value(MetricId::CpuTotal).unwrap_or(0.0)
            ),
        ),
        ("GPU", MetricId::GpuUtil, 100.0, gpu),
        (
            "RAM",
            MetricId::RamPct,
            100.0,
            format!("{:.0}%", snap.value(MetricId::RamPct).unwrap_or(0.0)),
        ),
        (
            "NET",
            MetricId::NetRx,
            snap.net_scale_bps as f32,
            format!(
                "↓{}",
                rate(f64::from(snap.value(MetricId::NetRx).unwrap_or(0.0)))
            ),
        ),
    ];
    for (i, (label, metric, max, value)) in rows.iter().enumerate() {
        let y = area.y + i as u16;
        if y >= area.bottom() {
            break;
        }
        let value_w = 16u16;
        let spark_w = area.width.saturating_sub(6 + value_w) as usize;
        let spark = super::widgets::sparkline(snap.history(*metric), spark_w, *max);
        let line = Line::from(vec![
            Span::styled(format!(" {label:<4} "), fg(theme.fg)),
            Span::styled(format!("{spark:>spark_w$}"), fg(theme.accent)),
            Span::styled(format!("{value:>w$}", w = value_w as usize), fg(theme.fg)),
        ]);
        buf.set_line(area.x, y, &line, area.width);
    }
}

pub fn clock(at: SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(at)
        .format("%H:%M:%S")
        .to_string()
}
