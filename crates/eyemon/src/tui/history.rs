//! The history screen (`h`): this machine or a target over the last hours or days.

use chrono::{Local, TimeZone};
use eyemon_core::model::MetricId;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use super::widgets::{fg, panel, render_panel};
use crate::app::State;
use crate::history::{LOCAL, Point, chart, columns, unix_now};
use crate::history_report::{event_line, label, scale, show};

/// Label column of the charts.
const LABEL: usize = 13;
/// Value column (the worst value of the window).
const VALUE: usize = 11;

fn when(t: i64, with_date: bool) -> String {
    Local
        .timestamp_opt(t, 0)
        .single()
        .map_or_else(String::new, |d| {
            if with_date {
                d.format("%m-%d %H:%M").to_string()
            } else {
                d.format("%H:%M").to_string()
            }
        })
}

pub fn draw(buf: &mut Buffer, area: Rect, state: &State) {
    let Some(view) = &state.ui.history else {
        return;
    };
    let theme = &state.theme;
    let now = unix_now();
    let (from, to) = view.window(now);
    let multi_day = view.span_s() > 86_400
        || Local
            .timestamp_opt(from, 0)
            .single()
            .map(|d| d.date_naive())
            != Local.timestamp_opt(to, 0).single().map(|d| d.date_naive());
    let data = view.data.clone().unwrap_or_default();
    let target = data
        .targets
        .get(view.target)
        .cloned()
        .unwrap_or_else(|| LOCAL.to_owned());
    let name = if target == LOCAL {
        state.host.clone()
    } else {
        target.clone()
    };
    let follow = if view.end.is_none() { " · live" } else { "" };
    let note = format!(
        "{name} · {} – {}{follow}",
        when(from, multi_day),
        when(to, multi_day)
    );

    ratatui::widgets::Widget::render(ratatui::widgets::Clear, area, buf);
    let block = panel(theme, "history", Some(note), false)
        .style(ratatui::style::Style::new().bg(super::to_tui(theme.bg)));
    let inner = render_panel(buf, area, block);
    if inner.height == 0 || inner.width < (LABEL + VALUE + 10) as u16 {
        return;
    }
    let mut y = inner.y;
    let x = inner.x + 1;
    let w = inner.width.saturating_sub(2) as usize;
    let mut put = |y: &mut u16, line: Line| {
        if *y < inner.y + inner.height {
            buf.set_line(x, *y, &line, w as u16);
            *y += 1;
        }
    };
    if let Some(err) = &data.error {
        put(&mut y, Line::styled(err.clone(), fg(theme.muted)));
        return;
    }

    // Charts in the dashboard's order, then extras (up, latency).
    let mine: Vec<&Point> = data.points.iter().filter(|p| p.target == target).collect();
    let mut metrics: Vec<&str> = mine.iter().map(|p| p.metric.as_str()).collect();
    metrics.dedup();
    let rank = |m: &str| {
        MetricId::from_key(m)
            .and_then(|id| MetricId::ALL.iter().position(|x| *x == id))
            .unwrap_or(usize::MAX)
    };
    metrics.sort_by_key(|m| (rank(m), *m));
    let chart_w = w.saturating_sub(LABEL + VALUE + 2);
    if metrics.is_empty() {
        put(
            &mut y,
            Line::styled("nothing recorded in this window", fg(theme.muted)),
        );
    }
    // Leave room for the axis and a few events.
    let room = (inner.height as usize).saturating_sub(5);
    for metric in metrics.iter().take(room) {
        let pts: Vec<&Point> = mine
            .iter()
            .copied()
            .filter(|p| p.metric == *metric)
            .collect();
        let cols = columns(&pts, from, to, view.step(), chart_w);
        let worst = pts.iter().map(|p| p.max).fold(f64::NEG_INFINITY, f64::max);
        put(
            &mut y,
            Line::from(vec![
                Span::styled(format!("{:<LABEL$}", label(metric)), fg(theme.fg)),
                Span::styled(chart(&cols, scale(metric, &pts)), fg(theme.accent)),
                Span::styled(format!(" {:>VALUE$}", show(metric, worst)), fg(theme.muted)),
            ]),
        );
    }
    if !metrics.is_empty() {
        // Time axis: the start, the middle and the end of the window.
        let (a, m, b) = (
            when(from, multi_day),
            when(from + (to - from) / 2, multi_day),
            when(to, multi_day),
        );
        let mut axis = format!("{:LABEL$}{a}", "");
        let mid = LABEL + chart_w / 2 - m.chars().count() / 2;
        let end = LABEL + chart_w - b.chars().count();
        while axis.chars().count() < mid {
            axis.push(' ');
        }
        axis.push_str(&m);
        while axis.chars().count() < end {
            axis.push(' ');
        }
        axis.push_str(&b);
        axis.push_str(&format!(" {:>VALUE$}", "max"));
        put(&mut y, Line::styled(axis, fg(theme.muted)));
    }

    let events: Vec<_> = data.events.iter().filter(|e| e.target == target).collect();
    y += 1;
    put(
        &mut y,
        Line::styled(format!("events ({})", events.len()), fg(theme.muted)),
    );
    let left = (inner.y + inner.height).saturating_sub(y) as usize;
    // The newest ones that fit, oldest first.
    for e in events.iter().skip(events.len().saturating_sub(left)) {
        let color = match e.severity.as_str() {
            "ERROR" => theme.status[2],
            "WARN" => theme.status[1],
            _ => theme.fg,
        };
        put(&mut y, Line::styled(event_line(e, !multi_day), fg(color)));
    }
}
