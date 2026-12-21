use super::{BG, DIM, SELECTED, TEXT};
use crate::app::{App, Input};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Position, Rect},
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};

struct ComposerLayout {
    lines: Vec<Line<'static>>,
    visible_rows: usize,
    cursor_row: usize,
    cursor_column: u16,
    scroll: u16,
}

pub(super) fn max_input_rows(area_height: u16) -> usize {
    usize::from(area_height.saturating_sub(8)).clamp(1, 8)
}

pub(super) fn height(app: &App, width: u16, max_rows: usize) -> u16 {
    let layout = layout(&app.composer, width, max_rows);
    (layout.visible_rows + app.completions().len()) as u16
}

pub(super) fn draw(frame: &mut Frame, app: &App, area: Rect, max_rows: usize) {
    let layout = layout(&app.composer, area.width, max_rows);
    let completions = app.completions();
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(layout.visible_rows as u16),
            Constraint::Length(completions.len() as u16),
        ])
        .split(area);
    frame.render_widget(
        Paragraph::new(layout.lines)
            .style(Style::default().fg(TEXT).bg(BG))
            .scroll((layout.scroll, 0)),
        rows[0],
    );
    if !completions.is_empty() {
        let lines = completions
            .iter()
            .enumerate()
            .map(|(index, (command, description))| {
                let selected = index == app.completion_index % completions.len();
                Line::from(vec![
                    Span::styled(
                        format!("{command:<9}"),
                        Style::default()
                            .fg(if selected { TEXT } else { DIM })
                            .bg(if selected { SELECTED } else { BG }),
                    ),
                    Span::styled(format!(" {description}"), Style::default().fg(DIM).bg(BG)),
                ])
            })
            .collect::<Vec<_>>();
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().bg(BG)),
            rows[1],
        );
    }
}

pub(super) fn cursor_position(app: &App, area: Rect, max_rows: usize) -> Position {
    let layout = layout(&app.composer, area.width, max_rows);
    let row = layout.cursor_row.saturating_sub(usize::from(layout.scroll)) as u16;
    Position {
        x: area
            .x
            .saturating_add(layout.cursor_column.min(area.width.saturating_sub(1))),
        y: area
            .y
            .saturating_add(row.min(area.height.saturating_sub(1))),
    }
}

fn layout(input: &Input, width: u16, max_rows: usize) -> ComposerLayout {
    let (lines, cursor_row, cursor_column) = visual_lines(input, width);
    let total_rows = lines.len().max(1);
    let cursor_row = cursor_row.min(total_rows - 1);
    let visible_rows = total_rows.min(max_rows.max(1));
    let scroll = cursor_row
        .saturating_sub(visible_rows - 1)
        .min(total_rows - visible_rows) as u16;
    ComposerLayout {
        lines,
        visible_rows,
        cursor_row,
        cursor_column,
        scroll,
    }
}

fn visual_lines(input: &Input, width: u16) -> (Vec<Line<'static>>, usize, u16) {
    let width = usize::from(width.max(8));
    let mut ranges = Vec::new();
    let mut start = 0;
    for (index, character) in input.chars.iter().enumerate() {
        if *character == '\n' {
            ranges.push((start, index));
            start = index + 1;
        }
    }
    ranges.push((start, input.chars.len()));

    let mut lines = Vec::new();
    let mut cursor_row = 0;
    let mut cursor_column = 0;
    for (range_index, (start, end)) in ranges.into_iter().enumerate() {
        let mut line = prefix(if range_index == 0 { "│ " } else { "  " });
        let mut line_width = 2;
        if input.cursor == start {
            cursor_row = lines.len();
            cursor_column = line_width as u16;
        }
        for index in start..end {
            let character = input.chars[index];
            let character_width = char_width(character);
            if line_width > 2 && line_width + character_width > width {
                lines.push(line);
                line = prefix("  ");
                line_width = 2;
            }
            if index == input.cursor {
                cursor_row = lines.len();
                cursor_column = line_width as u16;
            }
            line.spans.push(Span::styled(
                character.to_string(),
                if index == input.cursor {
                    Style::default().fg(BG).bg(TEXT)
                } else {
                    Style::default().fg(TEXT)
                },
            ));
            line_width += character_width;
        }
        if input.cursor == end {
            if line_width > 2 && line_width + 1 > width {
                lines.push(line);
                line = prefix("  ");
            }
            cursor_row = lines.len();
            cursor_column = line_width as u16;
            line.spans
                .push(Span::styled(" ", Style::default().fg(BG).bg(TEXT)));
        }
        lines.push(line);
    }
    (lines, cursor_row, cursor_column)
}

fn prefix(text: &str) -> Line<'static> {
    Line::from(Span::styled(text.to_owned(), Style::default().fg(DIM)))
}

fn char_width(character: char) -> usize {
    Line::from(character.to_string()).width()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered(lines: &[Line<'static>]) -> String {
        lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn long_and_multiline_input_scroll_to_the_cursor() {
        let mut input = Input::default();
        input.set_text(&format!("{}-TAIL-VISIBLE", "x".repeat(200)));
        let long = layout(&input, 20, 3);
        assert_eq!(long.visible_rows, 3);
        assert!(long.scroll > 0);
        assert!(rendered(&long.lines).contains("TAIL-VISIBLE"));

        input.set_text("one\ntwo\nthree\nfour\nfive");
        let multiline = layout(&input, 80, 3);
        assert_eq!(multiline.visible_rows, 3);
        assert!(multiline.scroll > 0);
        assert!(rendered(&multiline.lines).contains("five"));

        input.set_text("short");
        assert_eq!(layout(&input, 80, 3).scroll, 0);
    }
}
