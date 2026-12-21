use super::{CYAN, DIM, RED, TEXT, heading_style};
use crate::app::{App, Entry, Mode};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

pub(super) fn entry_lines(app: &App, entry: &Entry) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    match entry {
        Entry::User(text) => {
            if app.verbose {
                for line in text.lines() {
                    out.push(user_line(line));
                }
            } else if let Some(first) = first_line(text) {
                out.push(user_line(first));
            }
            out.push(Line::default());
        }
        Entry::System(text) => {
            if app.verbose {
                out.push(Line::from(Span::styled("System:", heading_style())));
                out.extend(text_lines(text, Style::default().fg(DIM)));
                out.push(Line::default());
            } else if let Some(first) = first_line(text) {
                out.push(Line::from(Span::styled(
                    first.to_owned(),
                    Style::default().fg(DIM),
                )));
            }
        }
        Entry::Assistant {
            reasoning,
            text,
            actions,
        } => {
            if let Some(reasoning) = reasoning {
                if app.verbose {
                    out.extend(text_lines(
                        reasoning,
                        Style::default().fg(DIM).add_modifier(Modifier::ITALIC),
                    ));
                } else {
                    let count = reasoning
                        .lines()
                        .filter(|line| !line.trim().is_empty())
                        .count();
                    out.push(Line::from(Span::styled(
                        format!("  ✻ thinking · {}", lines_word(count)),
                        Style::default().fg(DIM),
                    )));
                }
            }
            if !text.trim().is_empty() {
                for line in text.lines() {
                    out.push(indented_line(line, Style::default().fg(TEXT)));
                }
                out.push(Line::default());
            }
            if !actions.is_empty() {
                if app.verbose {
                    out.push(Line::from(Span::styled("Actions:", heading_style())));
                    for action in actions {
                        for line in action.lines() {
                            out.push(indented_line(line, Style::default().fg(CYAN)));
                        }
                    }
                } else if app.mode != Mode::Confirm {
                    if actions.len() > 1 {
                        out.push(Line::from(Span::styled(
                            format!("  ● Ran {} commands", actions.len()),
                            Style::default().fg(DIM),
                        )));
                    }
                    for (index, action) in actions.iter().enumerate() {
                        let mut command_lines =
                            action.lines().filter(|line| !line.trim().is_empty());
                        let first = command_lines.next().unwrap_or("").trim();
                        let more = command_lines.count();
                        let mark = match (actions.len(), index + 1 == actions.len()) {
                            (1, _) => "●",
                            (_, true) => "└",
                            _ => "├",
                        };
                        let mut text = format!("  {mark} Ran {first}");
                        if more > 0 {
                            text.push_str(&format!(" … +{}", lines_word(more)));
                        }
                        out.push(Line::from(Span::styled(text, Style::default().fg(DIM))));
                    }
                }
            }
        }
        Entry::Tool { code, output } => {
            if app.verbose {
                out.push(Line::from(Span::styled("Tool:", heading_style())));
                out.extend(text_lines(output, Style::default().fg(TEXT)));
            } else {
                let total = output
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .count();
                let first = first_line(output).unwrap_or("no output");
                let mut spans = vec![Span::styled("  ⎿ ", Style::default().fg(DIM))];
                if let Some(code) = code.filter(|code| *code != 0) {
                    spans.push(Span::styled(
                        format!("exit {code}"),
                        Style::default().fg(RED),
                    ));
                    if !first.is_empty() {
                        spans.push(Span::styled(
                            format!(" · {first}"),
                            Style::default().fg(DIM),
                        ));
                    }
                } else {
                    spans.push(Span::styled(first.to_owned(), Style::default().fg(DIM)));
                }
                if total > 1 {
                    spans.push(Span::styled(
                        format!(" · {}", lines_word(total)),
                        Style::default().fg(DIM),
                    ));
                }
                out.push(Line::from(spans));
            }
        }
    }
    out
}

fn user_line(text: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled("│ ", Style::default().fg(DIM)),
        Span::styled(text.to_owned(), Style::default().fg(TEXT)),
    ])
}

fn indented_line(text: &str, style: Style) -> Line<'static> {
    Line::from(vec![
        Span::styled("  ", style),
        Span::styled(text.to_owned(), style),
    ])
}

fn text_lines(text: &str, style: Style) -> Vec<Line<'static>> {
    text.lines()
        .map(|line| Line::from(Span::styled(line.to_owned(), style)))
        .collect()
}

fn first_line(text: &str) -> Option<&str> {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .map(str::trim)
}

fn lines_word(count: usize) -> String {
    if count == 1 {
        "1 line".to_owned()
    } else {
        format!("{count} lines")
    }
}
