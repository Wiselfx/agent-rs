use super::{ACCENT, DIM, TEXT, centered, heading_style, help_line, panel};
use crate::app::App;
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Clear, Paragraph, Wrap},
};

pub(super) fn draw_help(frame: &mut Frame, _app: &App, area: Rect) {
    let area = centered(area, 82, 86);
    frame.render_widget(Clear, area);
    let block = panel(" Help ").border_style(Style::default().fg(ACCENT));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines = vec![
        Line::from(Span::styled("Real local agent", heading_style())),
        Line::default(),
        help_line("/help", "show this help"),
        help_line("/login", "add or replace the saved provider"),
        help_line("/logout", "remove the saved provider"),
        help_line("/thinking", "select thinking effort (also F4)"),
        help_line("/y", "yolo mode: execute LM commands"),
        help_line("/c", "confirm mode: approve LM commands"),
        help_line("/u", "human mode: execute your commands"),
        help_line("/v", "toggle full tool calls, results, and thinking"),
        help_line("/exit", "quit when the agent is idle"),
        Line::default(),
        help_line("Enter", "submit a task"),
        help_line("Alt+Enter", "insert a newline (also Ctrl+J)"),
        help_line(
            "PgUp/PgDn",
            "scroll the transcript · mouse wheel also works",
        ),
        help_line("Ctrl+C", "interrupt the agent; clear input when idle"),
        help_line("Ctrl+D", "quit when idle and input is empty"),
        Line::default(),
        Line::from(Span::styled(
            "Confirm asks before LM commands · yolo executes · human runs your commands.",
            Style::default().fg(TEXT),
        )),
        Line::from(Span::styled(
            "Login is saved in mini-swe-agent's config directory with 0600 permissions.",
            Style::default().fg(DIM),
        )),
        Line::from(Span::styled(
            "CLI: -y yolo · -u human · -t task · -c config · -m model · -l cost · -o output",
            Style::default().fg(DIM),
        )),
        Line::from(Span::styled(
            "MSWEA_MINI_CONFIG_PATH optionally selects a config file.",
            Style::default().fg(DIM),
        )),
        Line::default(),
        Line::from(Span::styled(
            "Enter/Esc closes this panel",
            Style::default().fg(DIM),
        )),
    ];
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}
