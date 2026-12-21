use super::{BG, CYAN, DIM, RED, TEXT, panel};
use crate::app::{App, SPINNER, WeatherState};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};

/// Rows the weather panel takes on the main screen: a bordered panel with
/// two lines of live conditions on normal terminals, or a single compact
/// line when the terminal is very short.
pub(super) fn weather_rows(height: u16) -> u16 {
    if height < 8 { 1 } else { 4 }
}

pub(super) fn draw_weather(frame: &mut Frame, app: &App, area: Rect) {
    if area.height <= 1 {
        let line = match &app.weather {
            WeatherState::Ready(report) if app.weather_refreshing => {
                format!("{} {}", report.summary(), "· updating…")
            }
            WeatherState::Ready(report) => report.summary(),
            WeatherState::Loading => "Weather · New York: loading…".to_owned(),
            WeatherState::Unavailable(_) => {
                "Weather · New York: unavailable · /weather to retry".to_owned()
            }
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                line,
                Style::default().fg(CYAN).bg(BG),
            )))
            .style(Style::default().bg(BG)),
            area,
        );
        return;
    }

    let block = panel(" Weather · New York ");
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let lines: Vec<Line<'static>> = match &app.weather {
        WeatherState::Ready(report) => {
            let mut first = vec![
                Span::styled(format!("{} ", report.icon), Style::default().fg(CYAN)),
                Span::styled(
                    format!("{:.0}°F", report.temp_f),
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" ({:.0}°C) · {}", report.temp_c, report.condition),
                    Style::default().fg(TEXT),
                ),
            ];
            if app.weather_refreshing {
                first.push(Span::styled(" · updating…", Style::default().fg(DIM)));
            }
            let mut lines = vec![Line::from(first)];
            let details = report.details();
            if !details.is_empty() {
                lines.push(Line::from(Span::styled(details, Style::default().fg(DIM))));
            }
            lines
        }
        WeatherState::Loading => vec![
            Line::from(vec![
                Span::styled(
                    format!("{} ", SPINNER[app.spinner % SPINNER.len()]),
                    Style::default().fg(DIM),
                ),
                Span::styled(
                    "Loading live weather for New York…",
                    Style::default().fg(TEXT),
                ),
            ]),
            Line::from(Span::styled(
                "Live conditions · /weather refreshes",
                Style::default().fg(DIM),
            )),
        ],
        WeatherState::Unavailable(error) => vec![
            Line::from(Span::styled(
                "Weather in New York is unavailable right now.",
                Style::default().fg(RED),
            )),
            Line::from(Span::styled(
                format!("{error} · run /weather to retry"),
                Style::default().fg(DIM),
            )),
        ],
    };
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}
