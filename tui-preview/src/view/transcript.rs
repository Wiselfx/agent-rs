use super::{BG, CYAN, DIM, RED, TEXT, heading_style};
use crate::app::{App, Entry};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};

pub(super) fn draw_transcript(frame: &mut Frame, app: &mut App, area: Rect) {
    let lines = transcript_lines(app);
    let max_scroll = lines
        .len()
        .saturating_sub(area.height as usize)
        .min(u16::MAX as usize) as u16;
    if app.follow {
        app.scroll = max_scroll;
    } else {
        app.scroll = app.scroll.min(max_scroll);
        if app.scroll == max_scroll {
            app.follow = true;
        }
    }
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::default().fg(TEXT).bg(BG))
            .wrap(Wrap { trim: false })
            .scroll((app.scroll, 0)),
        area,
    );
}

fn transcript_lines(app: &App) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    for entry in &app.entries {
        match entry {
            Entry::User(text) => {
                for line in text.lines() {
                    out.push(user_line(line));
                }
                out.push(Line::default());
            }
            Entry::System(text) => {
                out.push(Line::from(Span::styled("System:", heading_style())));
                out.extend(text_lines(text, Style::default().fg(DIM)));
                out.push(Line::default());
            }
            Entry::Assistant {
                reasoning,
                text,
                actions,
            } => {
                if let Some(reasoning) = reasoning {
                    let count = reasoning
                        .lines()
                        .filter(|line| !line.trim().is_empty())
                        .count();
                    out.push(Line::from(Span::styled(
                        format!("  ✻ thinking · {}", lines_word(count)),
                        Style::default().fg(DIM),
                    )));
                }
                if !text.trim().is_empty() {
                    for line in text.lines() {
                        out.push(indented_line(line, Style::default().fg(TEXT)));
                    }
                    out.push(Line::default());
                }
                if !actions.is_empty() {
                    out.push(Line::from(Span::styled("Actions:", heading_style())));
                    for action in actions {
                        for line in action.lines() {
                            out.push(Line::from(vec![
                                Span::styled("  → ", Style::default().fg(CYAN)),
                                Span::styled(line.to_owned(), Style::default().fg(CYAN)),
                            ]));
                        }
                    }
                }
            }
            Entry::Tool { code, output } => {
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
