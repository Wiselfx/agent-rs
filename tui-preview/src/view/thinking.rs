use super::{ACCENT, DIM, SELECTED, TEXT, centered, heading_style, panel};
use crate::app::{App, Thinking};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Clear, Paragraph, Wrap},
};

pub(super) fn draw_thinking(frame: &mut Frame, app: &App, selected: usize, area: Rect) {
    let area = centered(area, 64, 72);
    frame.render_widget(Clear, area);
    let block = panel(" Thinking level ").border_style(Style::default().fg(ACCENT));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines = vec![
        Line::from(Span::styled(
            format!("Current effort: {}", app.thinking.label()),
            heading_style(),
        )),
        Line::default(),
    ];
    for (index, level) in Thinking::ALL.into_iter().enumerate() {
        let current = level == app.thinking;
        lines.push(Line::from(vec![
            Span::styled(
                format!(
                    " {} {:<8}",
                    if index == selected { ">" } else { " " },
                    level.label()
                ),
                Style::default()
                    .fg(if index == selected { TEXT } else { ACCENT })
                    .bg(if index == selected {
                        SELECTED
                    } else {
                        super::PANEL
                    }),
            ),
            Span::styled(
                if current { " (current)" } else { "" },
                Style::default().fg(DIM),
            ),
        ]));
    }
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        "Up/Down choose · Enter apply · Esc cancel",
        Style::default().fg(DIM),
    )));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}
