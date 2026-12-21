use super::{ACCENT, DIM, PANEL, SELECTED, TEXT, centered, heading_style, input_lines, panel};
use crate::app::{App, CustomField, CustomKind, Input, LoginState, ModelPicker, SPINNER};
use mini_swe_agent::models::{DiscoveredModel, LoginKind};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Clear, Paragraph, Wrap},
};

pub(super) fn draw_login(frame: &mut Frame, app: &App, state: &LoginState, area: Rect) {
    match state {
        LoginState::Chooser { selected } => {
            let inner = login_panel(frame, area, " Login ", 64, 46);
            let lines = vec![
                Line::from(Span::styled("Add a provider:", heading_style())),
                Line::default(),
                choice_line("OpenCode Go", "paste an OpenCode API key", *selected == 0),
                choice_line(
                    "Custom endpoint",
                    "OpenAI compatible or Anthropic Messages",
                    *selected == 1,
                ),
                Line::default(),
                Line::from(Span::styled(
                    "Up/Down choose · Enter continue · Esc cancel",
                    Style::default().fg(DIM),
                )),
            ];
            frame.render_widget(Paragraph::new(lines), inner);
        }
        LoginState::OpenCodeKey { input } => {
            let inner = login_panel(frame, area, " OpenCode Go ", 74, 42);
            let mut lines = vec![
                Line::from(Span::styled(
                    "Paste your OpenCode API key.",
                    heading_style(),
                )),
                Line::from(Span::styled(
                    "Input is masked. Login is saved with owner-only permissions.",
                    Style::default().fg(DIM),
                )),
                Line::default(),
            ];
            lines.extend(login_input_lines(
                input,
                "API key: ",
                "paste key",
                true,
                true,
            ));
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                "Enter fetch models · Esc cancel",
                Style::default().fg(DIM),
            )));
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
        LoginState::Custom(form) => {
            let inner = login_panel(frame, area, " Custom endpoint ", 88, 72);
            let provider_prompt = if form.focus == CustomField::Provider {
                "> Provider (Up/Down to choose)"
            } else {
                "  Provider (Tab to focus)"
            };
            let url_prompt = if form.focus == CustomField::Url {
                "> Base/full endpoint URL: "
            } else {
                "  Base/full endpoint URL: "
            };
            let key_prompt = if form.focus == CustomField::ApiKey {
                "> API key (optional): "
            } else {
                "  API key (optional): "
            };
            let mut lines = vec![
                Line::from(Span::styled(provider_prompt, heading_style())),
                choice_line(
                    "OpenAI compatible",
                    "OpenAI-compatible /models endpoint",
                    matches!(form.kind, CustomKind::OpenAi),
                ),
                choice_line(
                    "Anthropic Messages",
                    "Anthropic Messages endpoint",
                    matches!(form.kind, CustomKind::Anthropic),
                ),
                Line::default(),
            ];
            lines.extend(login_input_lines(
                &form.url,
                url_prompt,
                "https://provider.example/v1",
                false,
                form.focus == CustomField::Url,
            ));
            lines.extend(login_input_lines(
                &form.api_key,
                key_prompt,
                "optional; masked",
                true,
                form.focus == CustomField::ApiKey,
            ));
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                "Tab/BackTab move · Enter fetch · Esc cancel",
                Style::default().fg(DIM),
            )));
            lines.push(Line::from(Span::styled(
                "Credentials are saved locally with owner-only permissions.",
                Style::default().fg(DIM),
            )));
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
        LoginState::Fetching { kind, .. } => {
            let inner = login_panel(frame, area, " Discovering models ", 64, 38);
            let spinner = SPINNER[app.spinner % SPINNER.len()];
            let lines = vec![
                Line::from(Span::styled(
                    format!(
                        "{spinner} Fetching models from {}...",
                        login_kind_label(*kind)
                    ),
                    heading_style(),
                )),
                Line::default(),
                Line::from(Span::styled(
                    "Editing is disabled while the request is in flight.",
                    Style::default().fg(TEXT),
                )),
                Line::from(Span::styled(
                    "Esc cancels this login; a late result is ignored.",
                    Style::default().fg(DIM),
                )),
            ];
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
        LoginState::ModelPicker(picker) => draw_model_picker(frame, picker, area),
    }
}

fn draw_model_picker(frame: &mut Frame, picker: &ModelPicker, area: Rect) {
    let inner = login_panel(frame, area, " Select a model ", 96, 92);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(1),
            Constraint::Length(5),
            Constraint::Length(2),
        ])
        .split(inner);
    let mut filter_lines = vec![Line::from(Span::styled("Filter models:", heading_style()))];
    filter_lines.extend(input_lines(
        &picker.filter,
        "│ ",
        "name, id, capability, or modality",
    ));
    frame.render_widget(Paragraph::new(filter_lines), rows[0]);

    let indices = picker.filtered_indices();
    let lines = if indices.is_empty() {
        vec![Line::from(Span::styled(
            "No models match this filter.",
            Style::default().fg(DIM),
        ))]
    } else {
        indices
            .iter()
            .enumerate()
            .map(|(position, index)| {
                let model = &picker.models[*index];
                let selected = position == picker.selected;
                let background = if selected { SELECTED } else { PANEL };
                Line::from(vec![
                    Span::styled(
                        if selected { "> " } else { "  " },
                        Style::default().fg(ACCENT).bg(background),
                    ),
                    Span::styled(
                        model.name.clone(),
                        Style::default()
                            .fg(if selected { TEXT } else { ACCENT })
                            .bg(background),
                    ),
                    Span::styled(
                        format!(" · {}", model.id),
                        Style::default().fg(DIM).bg(background),
                    ),
                ])
            })
            .collect()
    };
    let selected = picker.selected.min(indices.len().saturating_sub(1));
    let visible = rows[1].height as usize;
    let offset = selected
        .saturating_sub(visible.saturating_sub(1))
        .min(u16::MAX as usize) as u16;
    frame.render_widget(Paragraph::new(lines).scroll((offset, 0)), rows[1]);

    let details = indices
        .get(picker.selected)
        .map(|index| model_details(&picker.models[*index]))
        .unwrap_or_else(|| {
            vec![Line::from(Span::styled(
                "No model selected.",
                Style::default().fg(DIM),
            ))]
        });
    frame.render_widget(Paragraph::new(details).wrap(Wrap { trim: false }), rows[2]);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(
                "Type to filter · Up/Down select · Enter use model · Esc cancel",
                Style::default().fg(DIM),
            )),
            Line::from(Span::styled(
                "Credentials stay in the owner-only login file.",
                Style::default().fg(DIM),
            )),
        ]),
        rows[3],
    );
}

fn model_details(model: &DiscoveredModel) -> Vec<Line<'static>> {
    let context = model
        .context_window
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".into());
    let output = model
        .output_limit
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".into());
    vec![
        Line::from(vec![
            Span::styled("Selected: ", heading_style()),
            Span::styled(model.name.clone(), Style::default().fg(TEXT)),
        ]),
        Line::from(Span::styled(
            format!("ID: {}", model.id),
            Style::default().fg(TEXT),
        )),
        Line::from(Span::styled(
            format!("Context window: {context} · Output limit: {output}"),
            Style::default().fg(TEXT),
        )),
        Line::from(Span::styled(
            format!("Capabilities: {}", joined_or_none(&model.capabilities)),
            Style::default().fg(TEXT),
        )),
        Line::from(Span::styled(
            format!("Modalities: {}", joined_or_none(&model.modalities)),
            Style::default().fg(TEXT),
        )),
    ]
}

fn login_panel(frame: &mut Frame, area: Rect, title: &str, x: u16, y: u16) -> Rect {
    let area = centered(area, x, y);
    frame.render_widget(Clear, area);
    let block = panel(title).border_style(Style::default().fg(ACCENT));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}

fn choice_line(label: &str, description: &str, selected: bool) -> Line<'static> {
    let background = if selected { SELECTED } else { PANEL };
    Line::from(vec![
        Span::styled(
            format!(" {} {:<20}", if selected { ">" } else { " " }, label),
            Style::default()
                .fg(if selected { TEXT } else { ACCENT })
                .bg(background),
        ),
        Span::styled(
            format!(" {description}"),
            Style::default().fg(DIM).bg(background),
        ),
    ])
}

fn login_input_lines(
    input: &Input,
    prompt: &str,
    placeholder: &str,
    masked: bool,
    focused: bool,
) -> Vec<Line<'static>> {
    let mut shown = if masked {
        Input {
            chars: vec!['•'; input.chars.len()],
            cursor: input.cursor,
        }
    } else {
        input.clone()
    };
    if !focused {
        shown.cursor = usize::MAX;
    }
    input_lines(&shown, prompt, placeholder)
}

fn login_kind_label(kind: LoginKind) -> &'static str {
    match kind {
        LoginKind::OpenCodeGo => "OpenCode Go",
        LoginKind::OpenAi => "the OpenAI-compatible endpoint",
        LoginKind::Anthropic => "the Anthropic Messages endpoint",
    }
}

fn joined_or_none(values: &[String]) -> String {
    if values.is_empty() {
        "none".into()
    } else {
        values.join(", ")
    }
}
