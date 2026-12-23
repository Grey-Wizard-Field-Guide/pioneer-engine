//! Tokyo Night, as the page's drawn screens use it, and the few line shapes every screen is made of.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

pub const BG: Color = Color::Rgb(0x1a, 0x1b, 0x26);
pub const SEL_BG: Color = Color::Rgb(0x28, 0x34, 0x57);
pub const FG: Color = Color::Rgb(0xc0, 0xca, 0xf5);
pub const TEXT: Color = Color::Rgb(0xa9, 0xb1, 0xd6);
pub const DIM: Color = Color::Rgb(0x56, 0x5f, 0x89);
pub const MUTED: Color = Color::Rgb(0x73, 0x7a, 0xa2);
pub const BLUE: Color = Color::Rgb(0x7a, 0xa2, 0xf7);
pub const PURPLE: Color = Color::Rgb(0xbb, 0x9a, 0xf7);
pub const GREEN: Color = Color::Rgb(0x9e, 0xce, 0x6a);
pub const RED: Color = Color::Rgb(0xf7, 0x76, 0x8e);
pub const AMBER: Color = Color::Rgb(0xe0, 0xaf, 0x68);
pub const CYAN: Color = Color::Rgb(0x7d, 0xcf, 0xff);

pub fn s(text: impl Into<String>, fg: Color) -> Span<'static> {
    Span::styled(text.into(), Style::new().fg(fg))
}
pub fn b(text: impl Into<String>, fg: Color) -> Span<'static> {
    Span::styled(text.into(), Style::new().fg(fg).add_modifier(Modifier::BOLD))
}

/// `Pioneer Engine › Settings › Services`
pub fn crumbs(parts: &[&str]) -> Line<'static> {
    let mut spans = vec![b(crate::PUBLIC_NAME, PURPLE)];
    for p in parts {
        spans.push(s(" › ", DIM));
        spans.push(b(p.to_string(), BLUE));
    }
    Line::from(spans)
}

pub fn blank() -> Line<'static> {
    Line::from("")
}

pub fn dim(text: impl Into<String>) -> Line<'static> {
    Line::from(s(text, DIM))
}
pub fn plain(text: impl Into<String>) -> Line<'static> {
    Line::from(s(text, TEXT))
}

/// Pads to a column width (in characters).
pub fn pad(text: &str, width: usize) -> String {
    let n = text.chars().count();
    if n >= width { format!("{text} ") } else { format!("{text}{}", " ".repeat(width - n)) }
}

/// One choice in a list: `▸ Label    detail` when chosen, `  Label    detail` otherwise.
pub fn item(selected: bool, label: &str, width: usize, rest: Vec<Span<'static>>) -> Line<'static> {
    let mut spans = if selected {
        vec![b("▸ ", BLUE), b(pad(label, width), FG)]
    } else {
        vec![s("  ", TEXT), s(pad(label, width), FG)]
    };
    spans.extend(rest);
    let line = Line::from(spans);
    if selected { line.style(Style::new().bg(SEL_BG)) } else { line }
}

/// `● running` in its colour.
pub fn dot(word: &str) -> Span<'static> {
    let colour = match word {
        "running" | "connected" | "answers" => GREEN,
        "starting" | "stopping" | "not connected" => AMBER,
        "not installed" | "not set" => DIM,
        _ => RED,
    };
    s(format!("● {word}"), colour)
}

/// A step of what an action did: `✓ label      detail`, indented by depth.
pub fn step(ok: Option<bool>, label: &str, detail: &str, depth: u8) -> Line<'static> {
    let indent = "    ".repeat(depth as usize);
    let (mark, colour) = match ok {
        Some(true) => ("✓ ", GREEN),
        Some(false) => ("✗ ", RED),
        None => ("· ", DIM),
    };
    let width = 31usize.saturating_sub(indent.len());
    Line::from(vec![
        s(format!("  {indent}"), TEXT),
        b(mark, colour),
        s(pad(label, width), FG),
        s(detail.to_string(), MUTED),
    ])
}

pub fn hint(text: &str) -> Line<'static> {
    dim(text.to_string())
}

/// A text box: `> value` with the cursor.
pub fn input(value: &str, hidden: bool, focused: bool) -> Line<'static> {
    let shown = if hidden { "•".repeat(value.chars().count()) } else { value.to_string() };
    let mut spans = vec![b("> ", if focused { BLUE } else { DIM }), s(shown, FG)];
    if focused {
        spans.push(Span::styled("▏", Style::new().fg(BLUE)));
    }
    Line::from(spans)
}
