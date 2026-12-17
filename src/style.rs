//! ANSI styling for the interactive terminal, using fx's dark theme palette
//! (`src/core/shared/theme.zig`, `fx_dark`): 256-color slots, mostly shades of
//! gray, with color only where fx uses it.

use std::{fmt::Display, io::IsTerminal, sync::OnceLock};

fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("NO_COLOR").map_or(true, |v| v.is_empty())
            && std::env::var("TERM").map_or(true, |v| v != "dumb")
            && std::io::stdout().is_terminal()
    })
}

pub fn paint(text: impl Display, codes: &str) -> String {
    if enabled() {
        format!("\x1b[{codes}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

pub fn bold(text: impl Display) -> String {
    paint(text, "1")
}
pub fn dim(text: impl Display) -> String {
    paint(text, "38;5;245")
}
pub fn italic(text: impl Display) -> String {
    paint(text, "3")
}
pub fn dim_italic(text: impl Display) -> String {
    paint(text, "3;38;5;245")
}
pub fn marker(text: impl Display) -> String {
    paint(text, "38;5;255")
}
pub fn red(text: impl Display) -> String {
    paint(text, "38;5;252")
}
pub fn green(text: impl Display) -> String {
    paint(text, "38;5;252")
}
pub fn yellow(text: impl Display) -> String {
    paint(text, "38;5;252")
}
pub fn cyan(text: impl Display) -> String {
    paint(text, "38;5;252")
}
pub fn bold_red(text: impl Display) -> String {
    paint(text, "1;38;5;252")
}
pub fn bold_green(text: impl Display) -> String {
    paint(text, "1;38;5;255")
}
pub fn bold_yellow(text: impl Display) -> String {
    paint(text, "1;38;5;255")
}

/// Terminal width in columns, following the Python port's fallback for redirected output.
pub fn width() -> usize {
    match crossterm::terminal::size() {
        Ok((width, _)) if width >= 20 => width as usize,
        _ => 80,
    }
}

pub fn rule() -> String {
    paint("─".repeat(width()), "38;5;240")
}

/// Whether progress lines can repaint in place on a terminal.
pub fn supports_progress() -> bool {
    enabled()
}

/// Indent every line of a multi-line block, for command previews.
pub fn indent(text: &str, prefix: &str) -> String {
    text.lines()
        .map(|line| format!("{prefix}{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}
