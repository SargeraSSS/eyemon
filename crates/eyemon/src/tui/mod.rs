//! Terminal UI: layout and panels.

use std::collections::VecDeque;

use eyemon_core::color::Color;
use eyemon_core::model::Level;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color as TuiColor, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::app::{EyeMode, State};
use crate::eye::{self, EyeView};

const SPARK: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Converts a core color into a ratatui color.
pub fn to_tui(color: Color) -> TuiColor {
    match color {
        Color::Reset => TuiColor::Reset,
        Color::Ansi(i) => TuiColor::Indexed(i),
        Color::Rgb(c) => TuiColor::Rgb(c.r, c.g, c.b),
    }
}

pub fn draw(frame: &mut Frame<'_>, state: &mut State) {
    let theme = &state.theme;
    let area = frame.area();
    frame.render_widget(
        Block::new().style(Style::new().bg(to_tui(theme.bg)).fg(to_tui(theme.fg))),
        area,
    );

    let footer = match state.eye_mode {
        EyeMode::Full => 1,
        _ => 3,
    };
    let [header, body, footer_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(footer),
    ])
    .areas(area);

    draw_header(frame.buffer_mut(), header, state);
    if state.eye_mode != EyeMode::Hidden {
        let view = EyeView {
            mood: &state.mood,
            theme: &state.theme,
            aspect: state.aspect,
            t: state.t,
            half_blocks: state.half_blocks,
        };
        eye::render(frame.buffer_mut(), body, state.shader.as_mut(), &view);
    }
    let theme = &state.theme;

    let [metrics, keys] = if footer > 1 {
        Layout::vertical([Constraint::Length(2), Constraint::Length(1)]).areas(footer_area)
    } else {
        [Rect::default(), footer_area]
    };
    if !metrics.is_empty() {
        let [cpu, ram] = Layout::vertical([Constraint::Length(1); 2]).areas(metrics);
        draw_metric(
            frame.buffer_mut(),
            cpu,
            "CPU",
            state.basic.cpu_pct,
            &state.cpu_hist,
            state,
        );
        draw_metric(
            frame.buffer_mut(),
            ram,
            "RAM",
            state.basic.ram_pct,
            &state.ram_hist,
            state,
        );
    }
    let key = Style::new().fg(to_tui(theme.accent));
    let label = Style::new().fg(to_tui(theme.muted));
    let keys_line = Line::from(vec![
        Span::styled(" q", key),
        Span::styled(" quit   ", label),
        Span::styled("e", key),
        Span::styled(" eye", label),
    ]);
    frame.render_widget(Paragraph::new(keys_line), keys);
}

fn draw_header(buf: &mut Buffer, area: Rect, state: &State) {
    let theme = &state.theme;
    let muted = Style::new().fg(to_tui(theme.muted));
    let left = Line::from(vec![
        Span::styled(
            " eyemon ",
            Style::new()
                .fg(to_tui(theme.fg))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(
                "local · preset {} · theme {} · eye {}",
                state.config.preset,
                theme.name,
                state.shader.name()
            ),
            muted,
        ),
    ]);
    buf.set_line(area.x, area.y, &left, area.width);

    let clock = chrono::Local::now().format("%H:%M:%S").to_string();
    let status = level_label(state.level);
    let right = Line::from(vec![
        Span::styled(
            format!("● {status}"),
            Style::new().fg(to_tui(theme.status(state.level))),
        ),
        Span::styled(format!("  {clock} "), muted),
    ]);
    let width = right.width() as u16;
    if area.width > width + 2 {
        buf.set_line(area.right() - width, area.y, &right, width);
    }
}

fn level_label(level: Level) -> &'static str {
    match level {
        Level::Calm => "CALM",
        Level::Alert => "ALERT",
        Level::Critical => "CRITICAL",
        Level::Down => "DOWN",
    }
}

/// ` CPU ▁▂▃▅▇  27%`: label, sparkline over the history, current value.
fn draw_metric(
    buf: &mut Buffer,
    area: Rect,
    label: &str,
    value: f32,
    hist: &VecDeque<f32>,
    state: &State,
) {
    let theme = &state.theme;
    if area.width < 16 {
        return;
    }
    let value_text = format!("{:>4.0}% ", value);
    let spark_w = (area.width as usize).saturating_sub(6 + value_text.len());
    let spark = sparkline(hist, spark_w, 100.0);
    let line = Line::from(vec![
        Span::styled(format!(" {label:<4} "), Style::new().fg(to_tui(theme.fg))),
        Span::styled(
            format!("{spark:>spark_w$}"),
            Style::new().fg(to_tui(theme.accent)),
        ),
        Span::styled(value_text, Style::new().fg(to_tui(theme.fg))),
    ]);
    buf.set_line(area.x, area.y, &line, area.width);
}

/// The last `width` values as block characters, scaled to `max`.
pub fn sparkline(hist: &VecDeque<f32>, width: usize, max: f32) -> String {
    let skip = hist.len().saturating_sub(width);
    hist.iter()
        .skip(skip)
        .map(|v| {
            let level = (v / max).clamp(0.0, 1.0);
            SPARK[((level * 7.0).round() as usize).min(7)]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparkline_scales_and_truncates() {
        let hist: VecDeque<f32> = [0.0, 50.0, 100.0, 200.0].into_iter().collect();
        assert_eq!(sparkline(&hist, 10, 100.0), "▁▅██");
        assert_eq!(sparkline(&hist, 2, 100.0), "██");
        assert_eq!(sparkline(&VecDeque::new(), 5, 100.0), "");
    }
}
