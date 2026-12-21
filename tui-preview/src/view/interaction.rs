use super::{CYAN, DIM, YELLOW, input_lines, panel};
use crate::app::ApprovalState;
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Clear, Paragraph, Wrap},
};

pub(super) fn height(state: &ApprovalState, width: u16, submission: bool) -> u16 {
    let lines = prompt_lines(state, submission);
    Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .line_count(width.saturating_sub(2).max(1))
        .saturating_add(2)
        .min(u16::MAX as usize) as u16
}

pub(super) fn draw_approval(frame: &mut Frame, state: &ApprovalState, area: Rect) {
    draw_prompt(frame, state, area, false);
}

pub(super) fn draw_submission(frame: &mut Frame, state: &ApprovalState, area: Rect) {
    draw_prompt(frame, state, area, true);
}

fn draw_prompt(frame: &mut Frame, state: &ApprovalState, area: Rect, submission: bool) {
    frame.render_widget(Clear, area);
    let title = if submission {
        " Agent wants to finish ".to_owned()
    } else {
        format!(" Agent wants to run {} actions ", state.commands.len())
    };
    let block = panel(title).border_style(Style::default().fg(YELLOW));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    frame.render_widget(
        Paragraph::new(prompt_lines(state, submission)).wrap(Wrap { trim: false }),
        inner,
    );
}

fn prompt_lines(state: &ApprovalState, submission: bool) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if !submission {
        for command in &state.commands {
            for line in command.lines() {
                lines.push(Line::from(Span::styled(
                    format!("  {line}"),
                    Style::default().fg(CYAN),
                )));
            }
        }
    }
    lines.extend(input_lines(&state.answer, "  ", ""));
    lines.push(Line::from(Span::styled(
        if submission {
            " Enter accept · comment adds task · Esc dismiss"
        } else {
            " Enter confirm · comment rejects · /y yolo · /u human"
        },
        Style::default().fg(DIM),
    )));
    lines
}
