use super::agent::redact_secret;
use super::input::{Edit, Input, edit_input};
use super::{AgentEvent, App, LoginSession, Modal, Tone};
use crossterm::event::{KeyCode, KeyEvent};
use mini_swe_agent::models::{DiscoveredModel, LoginKind, LoginRequest, fetch_models};
use std::thread;

#[derive(Clone, Copy)]
pub enum CustomKind {
    OpenAi,
    Anthropic,
}

impl CustomKind {
    fn login_kind(self) -> LoginKind {
        match self {
            Self::OpenAi => LoginKind::OpenAi,
            Self::Anthropic => LoginKind::Anthropic,
        }
    }

    fn toggled(self) -> Self {
        match self {
            Self::OpenAi => Self::Anthropic,
            Self::Anthropic => Self::OpenAi,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CustomField {
    Provider,
    Url,
    ApiKey,
}

impl CustomField {
    fn next(self) -> Self {
        match self {
            Self::Provider => Self::Url,
            Self::Url => Self::ApiKey,
            Self::ApiKey => Self::Provider,
        }
    }

    fn previous(self) -> Self {
        match self {
            Self::Provider => Self::ApiKey,
            Self::Url => Self::Provider,
            Self::ApiKey => Self::Url,
        }
    }
}

pub struct CustomForm {
    pub kind: CustomKind,
    pub url: Input,
    pub api_key: Input,
    pub focus: CustomField,
}

pub struct ModelPicker {
    pub models: Vec<DiscoveredModel>,
    pub filter: Input,
    pub selected: usize,
    api_key: String,
}

impl ModelPicker {
    fn new(models: Vec<DiscoveredModel>, api_key: String) -> Self {
        Self {
            models,
            filter: Input::default(),
            selected: 0,
            api_key,
        }
    }

    pub fn filtered_indices(&self) -> Vec<usize> {
        let needle = self.filter.text().to_lowercase();
        self.models
            .iter()
            .enumerate()
            .filter(|(_, model)| {
                needle.is_empty()
                    || model.name.to_lowercase().contains(&needle)
                    || model.id.to_lowercase().contains(&needle)
                    || model
                        .capabilities
                        .iter()
                        .any(|value| value.to_lowercase().contains(&needle))
                    || model
                        .modalities
                        .iter()
                        .any(|value| value.to_lowercase().contains(&needle))
            })
            .map(|(index, _)| index)
            .collect()
    }
}

pub enum LoginState {
    Chooser {
        selected: usize,
    },
    OpenCodeKey {
        input: Input,
    },
    Custom(CustomForm),
    Fetching {
        id: u64,
        kind: LoginKind,
        api_key: String,
    },
    ModelPicker(ModelPicker),
}

impl App {
    pub(super) fn handle_models_fetched(
        &mut self,
        id: u64,
        result: Result<Vec<DiscoveredModel>, String>,
    ) {
        let api_key = match self.modal.take() {
            Some(Modal::Login(LoginState::Fetching {
                id: active_id,
                api_key,
                ..
            })) if active_id == id => api_key,
            modal => {
                self.modal = modal;
                return;
            }
        };
        match result {
            Ok(models) => {
                self.modal = Some(Modal::Login(LoginState::ModelPicker(ModelPicker::new(
                    models, api_key,
                ))));
                self.notify(
                    Tone::Dim,
                    "Select a model. Login will be saved with owner-only permissions.",
                );
            }
            Err(error) => self.notify(Tone::Error, redact_secret(&error, &api_key)),
        }
    }

    pub(super) fn handle_login_key(
        &mut self,
        state: LoginState,
        key: KeyEvent,
    ) -> Option<LoginState> {
        match state {
            LoginState::Chooser { mut selected } => {
                match key.code {
                    KeyCode::Up | KeyCode::Down | KeyCode::Tab | KeyCode::BackTab => {
                        selected = (selected + 1) % 2;
                    }
                    KeyCode::Enter => {
                        return Some(if selected == 0 {
                            LoginState::OpenCodeKey {
                                input: Input::default(),
                            }
                        } else {
                            LoginState::Custom(CustomForm {
                                kind: CustomKind::OpenAi,
                                url: Input::default(),
                                api_key: Input::default(),
                                focus: CustomField::Provider,
                            })
                        });
                    }
                    KeyCode::Esc => return None,
                    _ => {}
                }
                Some(LoginState::Chooser { selected })
            }
            LoginState::OpenCodeKey { mut input } => {
                match edit_input(&mut input, key) {
                    Edit::Submit => {
                        let api_key = input.text().trim().to_owned();
                        if api_key.is_empty() {
                            self.notify(Tone::Warning, "An OpenCode API key is required.");
                            return Some(LoginState::OpenCodeKey { input });
                        }
                        return Some(self.start_fetch(LoginRequest {
                            kind: LoginKind::OpenCodeGo,
                            base_url: None,
                            api_key,
                        }));
                    }
                    Edit::Cancel => return None,
                    _ => {}
                }
                Some(LoginState::OpenCodeKey { input })
            }
            LoginState::Custom(mut form) => {
                match key.code {
                    KeyCode::Esc => return None,
                    KeyCode::Tab => {
                        form.focus = form.focus.next();
                        return Some(LoginState::Custom(form));
                    }
                    KeyCode::BackTab => {
                        form.focus = form.focus.previous();
                        return Some(LoginState::Custom(form));
                    }
                    KeyCode::Enter => {
                        let url = form.url.text().trim().to_owned();
                        if url.is_empty() {
                            self.notify(Tone::Warning, "A provider endpoint URL is required.");
                            return Some(LoginState::Custom(form));
                        }
                        return Some(self.start_fetch(LoginRequest {
                            kind: form.kind.login_kind(),
                            base_url: Some(url),
                            api_key: form.api_key.text().trim().to_owned(),
                        }));
                    }
                    _ => {}
                }
                match form.focus {
                    CustomField::Provider => match key.code {
                        KeyCode::Up
                        | KeyCode::Down
                        | KeyCode::Left
                        | KeyCode::Right
                        | KeyCode::Char(' ') => form.kind = form.kind.toggled(),
                        _ => {}
                    },
                    CustomField::Url => {
                        let _ = edit_input(&mut form.url, key);
                    }
                    CustomField::ApiKey => {
                        let _ = edit_input(&mut form.api_key, key);
                    }
                }
                Some(LoginState::Custom(form))
            }
            state @ LoginState::Fetching { .. } => {
                if key.code == KeyCode::Esc {
                    None
                } else {
                    Some(state)
                }
            }
            LoginState::ModelPicker(mut picker) => {
                let previous_filter = picker.filter.text();
                match edit_input(&mut picker.filter, key) {
                    Edit::Submit => {
                        let selected = picker.filtered_indices().get(picker.selected).copied();
                        if let Some(index) = selected {
                            let model = picker.models[index].clone();
                            let model_name = model.model_name.clone();
                            let config = model.config(&picker.api_key);
                            self.login_session = Some(LoginSession { config });
                            self.model = model_name.clone();
                            match self.persist_login() {
                                Ok(()) => self.notify(
                                    Tone::Success,
                                    format!("Logged in to {model_name}; saved with owner-only permissions."),
                                ),
                                Err(error) => self.notify(
                                    Tone::Warning,
                                    format!("Logged in to {model_name}, but could not save login: {error}"),
                                ),
                            }
                            return None;
                        }
                    }
                    Edit::Cancel => return None,
                    Edit::Up => {
                        let len = picker.filtered_indices().len();
                        if len > 0 {
                            picker.selected = picker.selected.saturating_sub(1).min(len - 1);
                        }
                    }
                    Edit::Down => {
                        let len = picker.filtered_indices().len();
                        if len > 0 {
                            picker.selected = (picker.selected + 1).min(len - 1);
                        }
                    }
                    Edit::Changed => {
                        if picker.filter.text() != previous_filter {
                            picker.selected = 0;
                        }
                    }
                    _ => {}
                }
                Some(LoginState::ModelPicker(picker))
            }
        }
    }

    pub(super) fn start_fetch(&mut self, request: LoginRequest) -> LoginState {
        self.login_generation = self.login_generation.wrapping_add(1);
        let id = self.login_generation;
        let kind = request.kind;
        let api_key = request.api_key.clone();
        let sender = self.sender.clone();
        let _ = thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                fetch_models(&request).map_err(|error| error.to_string())
            }))
            .unwrap_or_else(|_| Err("Model discovery worker panicked.".into()));
            let _ = sender.send(AgentEvent::ModelsFetched { id, result });
        });
        self.notify(Tone::Dim, "Fetching models...");
        LoginState::Fetching { id, kind, api_key }
    }
}
