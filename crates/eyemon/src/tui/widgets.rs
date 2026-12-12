//! Small drawing helpers: panels, area charts, bars and number formatting.

use eyemon_core::color::Color;
use eyemon_core::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::symbols::border;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Widget};

use super::to_tui;

const SPARK: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
/// Partial blocks from the bottom, 1/8 to 8/8.
const FILL: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

pub fn fg(color: Color) -> Style {
    Style::new().fg(to_tui(color))
}

/// A rounded panel with the title in the accent color and an optional note on the right.
pub fn panel<'a>(theme: &Theme, title: &'a str, note: Option<String>, dim: bool) -> Block<'a> {
    let title_color = if dim { theme.muted } else { theme.accent };
    let mut block = Block::new()
        .borders(Borders::ALL)
        .border_set(border::ROUNDED)
        .border_style(fg(theme.muted))
        .title(Line::from(Span::styled(
            format!(" {title} "),
            fg(title_color),
        )));
    if let Some(note) = note {
        block = block
            .title(Line::from(Span::styled(format!(" {note} "), fg(theme.muted))).right_aligned());
    }
    block
}

/// Renders the panel and returns its inner area.
pub fn render_panel(buf: &mut Buffer, area: Rect, block: Block<'_>) -> Rect {
    let inner = block.inner(area);
    block.render(area, buf);
    inner
}

/// A filled area chart of the newest values, right-aligned, scaled to `max`.
/// The color fades from the background at the bottom to `color` at the top.
pub fn area_chart(
    buf: &mut Buffer,
    area: Rect,
    values: &[f32],
    max: f32,
    color: Color,
    theme: &Theme,
) {
    if area.is_empty() || max <= 0.0 {
        return;
    }
    let h = f32::from(area.height);
    let n = values.len().min(area.width as usize);
    let recent = &values[values.len() - n..];
    let x0 = area.right() - n as u16;
    for (i, v) in recent.iter().enumerate() {
        let level = (v / max).clamp(0.0, 1.0) * h;
        let x = x0 + i as u16;
        for row in 0..area.height {
            let from_bottom = f32::from(row);
            let fill = (level - from_bottom).clamp(0.0, 1.0);
            if fill <= 0.0 {
                break;
            }
            let ch = if fill >= 1.0 {
                '█'
            } else {
                FILL[((fill * 8.0).round() as usize).clamp(1, 8) - 1]
            };
            let y = area.bottom() - 1 - row;
            let shade = shade_for(color, theme, (from_bottom + 1.0) / h);
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_char(ch).set_fg(to_tui(shade));
            }
        }
    }
}

/// `color` faded towards the background; `t = 1` is the full color.
pub fn shade_for(color: Color, theme: &Theme, t: f32) -> Color {
    match (color, theme.rgb) {
        (Color::Rgb(c), Some(rgb)) => Color::Rgb(rgb.bg.mix(c, 0.35 + 0.65 * t.clamp(0.0, 1.0))),
        _ => color,
    }
}

/// One line of sparkline characters for the newest values.
pub fn sparkline(values: &[f32], width: usize, max: f32) -> String {
    let skip = values.len().saturating_sub(width);
    values[skip..]
        .iter()
        .map(|v| {
            let level = if max > 0.0 {
                (v / max).clamp(0.0, 1.0)
            } else {
                0.0
            };
            SPARK[((level * 7.0).round() as usize).min(7)]
        })
        .collect()
}

/// `label ██████······ value` filling `area` (one row).
#[allow(clippy::too_many_arguments)] // a drawing call: every argument is a visual knob
pub fn bar(
    buf: &mut Buffer,
    area: Rect,
    label: &str,
    label_w: u16,
    frac: f32,
    value: &str,
    color: Color,
    theme: &Theme,
) {
    if area.height == 0 || area.width < label_w + value.len() as u16 + 4 {
        return;
    }
    let bar_w = area.width - label_w - value.len() as u16 - 2;
    let filled = ((frac.clamp(0.0, 1.0) * f32::from(bar_w)).round()) as u16;
    let line = Line::from(vec![
        Span::styled(format!("{label:<w$}", w = label_w as usize), fg(theme.fg)),
        Span::styled("█".repeat(filled as usize), fg(color)),
        Span::styled("·".repeat((bar_w - filled) as usize), fg(theme.muted)),
        Span::raw("  "),
        Span::styled(value.to_owned(), fg(theme.fg)),
    ]);
    buf.set_line(area.x, area.y, &line, area.width);
}

/// A row of `key value` pairs separated by dots: `load 1.1 · 52°C · up 3h`.
/// One `key value` pair in a facts line; `color` overrides the value color.
#[derive(Debug, Clone)]
pub struct Fact {
    pub key: String,
    pub value: String,
    pub color: Option<Color>,
}

impl Fact {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Fact {
            key: key.into(),
            value: value.into(),
            color: None,
        }
    }

    pub fn color(mut self, color: Option<Color>) -> Self {
        self.color = color;
        self
    }
}

pub fn facts<'a>(theme: &Theme, lead: Option<(String, Color)>, items: &[Fact]) -> Line<'a> {
    let mut spans = Vec::new();
    if let Some((text, color)) = lead {
        spans.push(Span::styled(text, fg(color).add_modifier(Modifier::BOLD)));
        spans.push(Span::raw("  "));
    }
    for (i, f) in items.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(" · ", fg(theme.muted)));
        }
        if !f.key.is_empty() {
            spans.push(Span::styled(format!("{} ", f.key), fg(theme.muted)));
        }
        spans.push(Span::styled(
            f.value.clone(),
            fg(f.color.unwrap_or(theme.fg)),
        ));
    }
    Line::from(spans)
}

pub fn gib(bytes: u64) -> String {
    let g = bytes as f64 / (1u64 << 30) as f64;
    if g >= 100.0 {
        format!("{g:.0} GiB")
    } else {
        format!("{g:.1} GiB")
    }
}

pub fn bytes(bytes: u64) -> String {
    let b = bytes as f64;
    match b {
        b if b >= (1u64 << 30) as f64 => format!("{:.1} GiB", b / (1u64 << 30) as f64),
        b if b >= (1u64 << 20) as f64 => format!("{:.0} MiB", b / (1u64 << 20) as f64),
        b if b >= 1024.0 => format!("{:.0} KiB", b / 1024.0),
        b => format!("{b:.0} B"),
    }
}

/// Bytes per second as `41.2 MB/s`, `512 KB/s`, `0 B/s`.
pub fn rate(bps: f64) -> String {
    match bps {
        b if b >= 1e9 => format!("{:.1} GB/s", b / 1e9),
        b if b >= 1e6 => format!("{:.1} MB/s", b / 1e6),
        b if b >= 1e3 => format!("{:.0} KB/s", b / 1e3),
        b => format!("{b:.0} B/s"),
    }
}

pub fn uptime(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(rate(41_234_567.0), "41.2 MB/s");
        assert_eq!(rate(512_000.0), "512 KB/s");
        assert_eq!(rate(3.0), "3 B/s");
        assert_eq!(gib(8_600_000_000), "8.0 GiB");
        assert_eq!(gib(512 * (1 << 30)), "512 GiB");
        assert_eq!(bytes(20480), "20 KiB");
        assert_eq!(uptime(12 * 86_400 + 4 * 3600 + 5), "12d 4h");
        assert_eq!(uptime(3 * 3600 + 120), "3h 2m");
    }

    #[test]
    fn sparkline_scales_and_truncates() {
        assert_eq!(sparkline(&[0.0, 50.0, 100.0, 200.0], 10, 100.0), "▁▅██");
        assert_eq!(sparkline(&[0.0, 50.0, 100.0, 200.0], 2, 100.0), "██");
        assert_eq!(sparkline(&[], 5, 100.0), "");
    }

    #[test]
    fn area_chart_fills_from_the_bottom() {
        let theme = Theme::ansi();
        let area = Rect::new(0, 0, 4, 2);
        let mut buf = Buffer::empty(area);
        area_chart(
            &mut buf,
            area,
            &[0.0, 25.0, 50.0, 100.0],
            100.0,
            theme.accent,
            &theme,
        );
        let rows: Vec<String> = (0..2)
            .map(|y| (0..4).map(|x| buf[(x, y)].symbol().to_owned()).collect())
            .collect();
        assert_eq!(rows, ["   █", " ▄██"]);
    }
}
