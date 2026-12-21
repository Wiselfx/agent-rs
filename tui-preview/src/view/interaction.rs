use super::{ACCENT, DIM, TEXT, centered, heading_style, input_lines, panel};
use crate::app::ApprovalState;
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Clear, Paragraph, Wrap},
};

pub(super) fn draw_approval(frame: &mut Frame, state: &ApprovalState, area: Rect) {
    draw_prompt(frame, state, area, false);
}

pub(super) fn draw_submission(frame: &mut Frame, state: &ApprovalState, area: Rect) {
    draw_prompt(frame, state, area, true);
}

fn draw_prompt(frame: &mut Frame, state: &ApprovalState, area: Rect, submission: bool) {
    let area = centered(area, 88, 72);
    frame.render_widget(Clear, area);
    let title = if submission {
        " Confirm submission "
    } else {
        " Confirm actions "
    };
    let block = panel(title).border_style(Style::default().fg(ACCENT));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let heading = if submission {
        "Agent wants to finish. Enter accepts; text adds a new task or comment.".to_owned()
    } else {
        format!("Execute {} action(s)?", state.commands.len())
    };
    let mut lines = vec![
        Line::from(Span::styled(heading, heading_style())),
        Line::default(),
    ];
    if !submission {
        for command in &state.commands {
            for line in command.lines() {
                lines.push(Line::from(Span::styled(
                    format!("  {line}"),
                    Style::default().fg(TEXT),
                )));
            }
        }
        lines.push(Line::default());
    }
    lines.extend(input_lines(
        &state.answer,
        "│ ",
        if submission {
            "Enter accepts; text continues"
        } else {
            "Enter confirms; text rejects"
        },
    ));
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        "Enter confirm · text/Esc reject · /y yolo · /c confirm · /u human",
        Style::default().fg(DIM),
    )));
    lines.push(Line::from(Span::styled(
        "Ctrl+C interrupts the agent",
        Style::default().fg(DIM),
    )));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}
