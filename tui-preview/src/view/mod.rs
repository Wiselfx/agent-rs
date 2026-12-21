use crate::app::{App, Input, Modal, SPINNER, Tone};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph, Wrap},
};

mod composer;
mod help;
mod interaction;
mod login;
mod thinking;
mod transcript;

const BG: Color = Color::Rgb(0, 0, 0);
const PANEL: Color = Color::Rgb(18, 18, 22);
const SELECTED: Color = Color::Rgb(38, 38, 44);
const BORDER: Color = Color::Rgb(55, 55, 60);
const TEXT: Color = Color::Rgb(235, 235, 235);
const DIM: Color = Color::Rgb(128, 128, 128);
const ACCENT: Color = Color::Rgb(190, 190, 190);
const GREEN: Color = Color::Rgb(144, 214, 144);
const YELLOW: Color = Color::Rgb(224, 190, 110);
const RED: Color = Color::Rgb(232, 130, 130);
const CYAN: Color = Color::Rgb(130, 190, 232);

fn retained_lines(app: &App) -> Vec<Line<'static>> {
    app.entries
        .iter()
        .flat_map(|entry| transcript::entry_lines(app, entry))
        .collect()
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(BG)), area);
    let composer_max_rows = composer::max_input_rows(area.height);
    let composer_height = composer::height(app, area.width, composer_max_rows);
    let notice_height = if app.notice.is_some() { 1 } else { 0 };
    let interaction_height = match &app.modal {
        Some(Modal::Approval(state)) => interaction::height(state, area.width, false),
        Some(Modal::Submission(state)) => interaction::height(state, area.width, true),
        _ => 0,
    };
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(notice_height),
            Constraint::Length(interaction_height),
            Constraint::Length(composer_height),
            Constraint::Length(1),
        ])
        .split(area);

    draw_header(frame, app, rows[0]);
    draw_transcript(frame, app, rows[1]);
    draw_notice(frame, app, rows[2]);
    match &app.modal {
        Some(Modal::Approval(state)) => interaction::draw_approval(frame, state, rows[3]),
        Some(Modal::Submission(state)) => interaction::draw_submission(frame, state, rows[3]),
        Some(modal) => draw_modal(frame, app, modal, area),
        None => {}
    }
    composer::draw(frame, app, rows[4], composer_max_rows);
    draw_footer(frame, app, rows[5]);
    if app.modal.is_none() {
        frame.set_cursor_position(composer::cursor_position(app, rows[4], composer_max_rows));
    }
}

fn draw_transcript(frame: &mut Frame, app: &mut App, area: Rect) {
    if area.height == 0 {
        return;
    }
    let lines = retained_lines(app);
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

fn draw_header(frame: &mut Frame, app: &App, area: Rect) {
    let mut spans = vec![
        Span::styled(
            "mini",
            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(
                " · step {} · {} · {}",
                app.step,
                fmt_cost(app.cost),
                app.mode.label()
            ),
            Style::default().fg(DIM),
        ),
    ];
    if app.is_thinking() {
        spans.push(Span::styled(
            " · • Thinking",
            Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!(" · {}", app.thinking.label()),
            Style::default().fg(DIM),
        ));
        spans.push(Span::styled(
            format!(" {}", SPINNER[app.spinner % SPINNER.len()]),
            Style::default().fg(GREEN),
        ));
    } else {
        spans.push(Span::styled(
            format!(" · thinking {}", app.thinking.label()),
            Style::default().fg(DIM),
        ));
        if app.running {
            spans.push(Span::styled(
                format!(" {}", SPINNER[app.spinner % SPINNER.len()]),
                Style::default().fg(DIM),
            ));
        }
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(BG)),
        area,
    );
}

fn draw_notice(frame: &mut Frame, app: &App, area: Rect) {
    if let Some(notice) = &app.notice {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                notice.text.clone(),
                Style::default().fg(tone_color(notice.tone)),
            )))
            .style(Style::default().bg(BG)),
            area,
        );
    }
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let context = if app.context_window > 0 {
        format!(
            "{}/{} {:.0}%",
            fmt_tokens(app.context_tokens),
            fmt_tokens(app.context_window),
            100.0 * app.context_tokens as f64 / app.context_window as f64
        )
    } else {
        fmt_tokens(app.context_tokens)
    };
    let cache_hit = if app.prompt_tokens > 0 {
        100.0 * app.cached_tokens as f64 / app.prompt_tokens as f64
    } else {
        0.0
    };
    let footer = format!("{} · ctx {} · cache {:.0}%", app.model, context, cache_hit);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(footer, Style::default().fg(DIM))))
            .style(Style::default().bg(BG)),
        area,
    );
}

fn draw_modal(frame: &mut Frame, app: &App, modal: &Modal, area: Rect) {
    match modal {
        Modal::Help => help::draw_help(frame, app, area),
        Modal::Login(state) => login::draw_login(frame, app, state, area),
        Modal::Approval(_) | Modal::Submission(_) => {}
        Modal::Thinking { selected } => thinking::draw_thinking(frame, app, *selected, area),
    }
}

fn input_lines(input: &Input, prompt: &str, placeholder: &str) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut first = true;
    for (index, ch) in input.chars.iter().enumerate() {
        if *ch == '\n' {
            lines.push(input_line(
                input,
                start,
                index,
                if first { prompt } else { "  " },
                placeholder,
                first,
            ));
            first = false;
            start = index + 1;
        }
    }
    lines.push(input_line(
        input,
        start,
        input.chars.len(),
        if first { prompt } else { "  " },
        placeholder,
        first,
    ));
    lines
}

fn input_line(
    input: &Input,
    start: usize,
    end: usize,
    prompt: &str,
    placeholder: &str,
    first: bool,
) -> Line<'static> {
    let mut spans = vec![Span::styled(prompt.to_owned(), Style::default().fg(DIM))];
    for index in start..end {
        let ch = input.chars[index];
        let style = if index == input.cursor {
            Style::default().fg(BG).bg(TEXT)
        } else {
            Style::default().fg(TEXT)
        };
        spans.push(Span::styled(ch.to_string(), style));
    }
    if input.cursor == end {
        spans.push(Span::styled(" ", Style::default().fg(BG).bg(TEXT)));
    }
    if first && input.chars.is_empty() && !placeholder.is_empty() {
        spans.push(Span::styled(
            placeholder.to_owned(),
            Style::default().fg(DIM),
        ));
    }
    Line::from(spans)
}

fn centered(area: Rect, percent_x: u16, percent_y: u16) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    let horizontal = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1]);
    horizontal[1]
}

fn panel(title: impl Into<String>) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER))
        .title(title.into())
        .style(Style::default().bg(PANEL).fg(TEXT))
}

fn help_line(command: &str, description: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{command:<10}"), Style::default().fg(ACCENT)),
        Span::styled(description.to_owned(), Style::default().fg(TEXT)),
    ])
}

fn heading_style() -> Style {
    Style::default().fg(GREEN).add_modifier(Modifier::BOLD)
}

fn tone_color(tone: Tone) -> Color {
    match tone {
        Tone::Dim => DIM,
        Tone::Success => GREEN,
        Tone::Warning => YELLOW,
        Tone::Error => RED,
    }
}

fn fmt_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

fn fmt_cost(cost: f64) -> String {
    if cost == 0.0 {
        "$0.00".into()
    } else if cost < 0.01 {
        format!("${cost:.6}")
    } else if cost < 1.0 {
        format!("${cost:.4}")
    } else {
        format!("${cost:.2}")
    }
}
