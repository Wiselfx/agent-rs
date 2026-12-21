use crate::args::RunOptions;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use mini_swe_agent::{
    Json, Map,
    agents::AgentStats,
    content::{get_content_string, message_role},
    control::CancellationToken,
    models::DiscoveredModel,
};
use serde_json::Value;
use std::{
    env,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread,
};

mod agent;
mod input;
mod interaction;
mod login;
mod session;
mod thinking;
mod weather;

pub use crate::args::Mode;
use agent::{message_reasoning, redact_secret, run_agent};
pub use input::Input;
use input::{Edit, edit_input, insert_login_text};
pub use interaction::{ApprovalState, InteractionResponse};
pub use login::{CustomField, CustomKind, LoginState, ModelPicker};
pub use thinking::Thinking;
use weather::fetch_new_york_weather;
pub use weather::{WeatherReport, WeatherState};

pub const COMMANDS: [(&str, &str); 9] = [
    ("/help", "show controls"),
    ("/exit", "quit when the agent is idle"),
    ("/login", "add or replace the saved provider"),
    ("/logout", "remove the saved provider"),
    ("/weather", "show New York weather"),
    ("/thinking", "select thinking effort"),
    ("/y", "yolo mode: execute LM commands"),
    ("/c", "confirm mode: approve LM commands"),
    ("/u", "human mode: execute your commands"),
];
pub const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

#[derive(Clone, Copy)]
pub enum Tone {
    Dim,
    Success,
    Warning,
    Error,
}

pub enum Entry {
    User(String),
    System(String),
    Assistant {
        reasoning: Option<String>,
        text: String,
        actions: Vec<String>,
    },
    Tool {
        code: Option<i32>,
        output: String,
    },
}

pub struct Notice {
    pub tone: Tone,
    pub text: String,
}

struct LoginSession {
    config: Map,
}

pub enum Modal {
    Help,
    Login(LoginState),
    Approval(ApprovalState),
    Submission(ApprovalState),
    Thinking { selected: usize },
}

pub enum AgentEvent {
    Ready {
        model: String,
        mode: Mode,
    },
    Messages {
        messages: Vec<Json>,
        stats: AgentStats,
    },
    Finished(Result<Json, String>),
    ModelsFetched {
        id: u64,
        result: Result<Vec<DiscoveredModel>, String>,
    },
    Approval {
        commands: Vec<String>,
        response: Sender<InteractionResponse>,
    },
    HumanInput {
        response: Sender<InteractionResponse>,
    },
    Submission {
        response: Sender<InteractionResponse>,
    },
    WeatherFetched(Result<WeatherReport, String>),
}

pub struct App {
    pub composer: Input,
    pub entries: Vec<Entry>,
    pub running: bool,
    pub spinner: usize,
    pub step: u64,
    pub cost: f64,
    pub model: String,
    pub mode: Mode,
    pub thinking: Thinking,
    pub context_tokens: u64,
    pub context_window: u64,
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    pub cache_write_tokens: u64,
    pub notice: Option<Notice>,
    pub modal: Option<Modal>,
    pub weather: WeatherState,
    pub weather_refreshing: bool,
    pub scroll: u16,
    pub follow: bool,
    pub quit: bool,
    pub completion_prefix: Option<String>,
    pub completion_index: usize,
    sender: Sender<AgentEvent>,
    receiver: Receiver<AgentEvent>,
    history: Vec<String>,
    history_index: Option<usize>,
    skip_initial: bool,
    login_session: Option<LoginSession>,
    login_generation: u64,
    pending_human: Option<Sender<InteractionResponse>>,
    cancellation: Option<CancellationToken>,
    options: RunOptions,
    shared_mode: Arc<Mutex<Mode>>,
}

impl App {
    pub fn new(options: RunOptions) -> Self {
        let (sender, receiver) = mpsc::channel();
        spawn_weather_fetch(sender.clone());
        let mut model = options
            .model_name
            .clone()
            .or_else(|| env::var("MSWEA_MODEL_NAME").ok())
            .unwrap_or_else(|| "model not configured".into());
        let mut thinking = Thinking::default();
        let mut login_session = None;
        let mut notice = Notice {
            tone: Tone::Dim,
            text: "Weather in New York above · Enter a task · /help for controls".into(),
        };
        match session::load() {
            Ok(Some(saved)) => {
                if options.model_name.is_none() {
                    if let Some(saved_name) = saved.config.get("model_name").and_then(Value::as_str)
                    {
                        model = saved_name.to_owned();
                    }
                }
                thinking = saved
                    .thinking
                    .as_deref()
                    .and_then(Thinking::parse)
                    .unwrap_or_default();
                notice = Notice {
                    tone: Tone::Success,
                    text: format!("Restored saved login for {model} · /logout removes it"),
                };
                login_session = Some(LoginSession {
                    config: saved.config,
                });
            }
            Ok(None) => {}
            Err(error) => {
                notice = Notice {
                    tone: Tone::Warning,
                    text: error,
                };
            }
        }
        let shared_mode = Arc::new(Mutex::new(options.mode));
        Self {
            composer: Input::default(),
            entries: Vec::new(),
            running: false,
            spinner: 0,
            step: 0,
            cost: 0.0,
            model,
            mode: options.mode,
            thinking,
            context_tokens: 0,
            context_window: 0,
            prompt_tokens: 0,
            cached_tokens: 0,
            cache_write_tokens: 0,
            notice: Some(notice),
            modal: None,
            weather: WeatherState::Loading,
            weather_refreshing: false,
            scroll: 0,
            follow: true,
            quit: false,
            completion_prefix: None,
            completion_index: 0,
            sender,
            receiver,
            history: Vec::new(),
            history_index: None,
            skip_initial: false,
            login_session,
            login_generation: 0,
            pending_human: None,
            cancellation: None,
            options,
            shared_mode,
        }
    }

    pub fn start_task(&mut self, task: String) {
        self.composer.set_text(&task);
        self.submit();
    }

    pub(super) fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        *self
            .shared_mode
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = mode;
    }

    pub(super) fn persist_login(&self) -> Result<(), String> {
        if let Some(session) = &self.login_session {
            session::save(&session.config, self.thinking.label())?;
        }
        Ok(())
    }

    pub fn completions(&self) -> Vec<(&'static str, &'static str)> {
        let Some(prefix) = &self.completion_prefix else {
            return Vec::new();
        };
        COMMANDS
            .iter()
            .copied()
            .filter(|(command, _)| command.starts_with(prefix))
            .collect()
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if self.running
            && key.code == KeyCode::Char('c')
            && key
                .modifiers
                .contains(crossterm::event::KeyModifiers::CONTROL)
        {
            self.interrupt();
            return;
        }
        if self.modal.is_some() {
            self.handle_modal(key);
            return;
        }
        match key.code {
            KeyCode::F(1) => {
                self.modal = Some(Modal::Help);
                return;
            }
            KeyCode::F(4) => {
                self.modal = Some(Modal::Thinking {
                    selected: self.thinking.index(),
                });
                return;
            }
            KeyCode::PageUp => {
                self.follow = false;
                self.scroll = self.scroll.saturating_sub(10);
                return;
            }
            KeyCode::PageDown => {
                self.follow = false;
                self.scroll = self.scroll.saturating_add(10);
                return;
            }
            _ => {}
        }
        match edit_input(&mut self.composer, key) {
            Edit::Changed => self.update_completion(),
            Edit::Submit => self.submit(),
            Edit::Newline => {
                self.composer.insert('\n');
                self.clear_completion();
            }
            Edit::Complete => self.complete(false),
            Edit::CompleteBack => self.complete(true),
            Edit::Up => {
                if !self.move_completion(true) {
                    self.history_previous();
                }
            }
            Edit::Down => {
                if !self.move_completion(false) {
                    self.history_next();
                }
            }
            Edit::Cancel => {
                if self.completion_prefix.is_some() {
                    self.clear_completion();
                } else {
                    self.composer.clear();
                }
            }
            Edit::Interrupt => self.interrupt(),
            Edit::Eof => {
                if self.running {
                    self.notify(
                        Tone::Warning,
                        "Wait for the agent to finish before quitting.",
                    );
                } else if self.composer.chars.is_empty() {
                    self.quit = true;
                } else {
                    self.composer.delete();
                }
            }
            Edit::Ignored => {}
        }
    }

    pub fn paste(&mut self, text: &str) {
        match self.modal.as_mut() {
            Some(Modal::Help) => {}
            Some(Modal::Approval(state) | Modal::Submission(state)) => {
                insert_login_text(&mut state.answer, text)
            }
            Some(Modal::Thinking { .. }) => {}
            Some(Modal::Login(state)) => match state {
                LoginState::OpenCodeKey { input } => insert_login_text(input, text),
                LoginState::Custom(form) => match form.focus {
                    CustomField::Provider => {}
                    CustomField::Url => insert_login_text(&mut form.url, text),
                    CustomField::ApiKey => insert_login_text(&mut form.api_key, text),
                },
                LoginState::ModelPicker(picker) => {
                    insert_login_text(&mut picker.filter, text);
                    picker.selected = 0;
                }
                LoginState::Chooser { .. } | LoginState::Fetching { .. } => {}
            },
            None => {
                self.composer.insert_str(text);
                self.update_completion();
            }
        }
    }

    pub fn tick(&mut self) {
        self.spinner = self.spinner.wrapping_add(1);
        loop {
            match self.receiver.try_recv() {
                Ok(event) => self.handle_event(event),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.running {
                        self.running = false;
                        self.notify(Tone::Error, "Agent worker disconnected.");
                    }
                    break;
                }
            }
        }
    }

    fn handle_event(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::Ready { model, mode } => {
                if self.login_session.is_none() {
                    self.model = model;
                }
                self.set_mode(mode);
            }
            AgentEvent::Messages { messages, stats } => {
                self.step = stats.step;
                self.cost = stats.cost;
                self.context_tokens = stats.context_tokens;
                self.context_window = stats.context_window;
                self.prompt_tokens = stats.prompt_tokens;
                self.cached_tokens = stats.cached_tokens;
                self.cache_write_tokens = stats.cache_write_tokens;
                if self.skip_initial {
                    self.skip_initial = false;
                    return;
                }
                for message in messages {
                    self.push_message(message);
                }
            }
            AgentEvent::Finished(result) => {
                self.running = false;
                self.pending_human = None;
                self.cancellation = None;
                if matches!(&self.modal, Some(Modal::Approval(_) | Modal::Submission(_))) {
                    self.modal = None;
                }
                match result {
                    Ok(extra) => {
                        let status = extra
                            .get("exit_status")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown");
                        let tone = if status == "Submitted" {
                            Tone::Success
                        } else {
                            Tone::Warning
                        };
                        self.notify(tone, format!("Agent finished: {status}"));
                    }
                    Err(error) => self.notify(Tone::Error, error),
                }
            }
            AgentEvent::ModelsFetched { id, result } => {
                self.handle_models_fetched(id, result);
            }
            AgentEvent::Approval { commands, response } => {
                self.modal = Some(Modal::Approval(ApprovalState {
                    commands,
                    answer: Input::default(),
                    response,
                }));
            }
            AgentEvent::HumanInput { response } => {
                self.pending_human = Some(response);
                self.notify(
                    Tone::Dim,
                    "Human mode: type a command · Enter executes · /c or /y switches mode",
                );
            }
            AgentEvent::Submission { response } => {
                self.modal = Some(Modal::Submission(ApprovalState {
                    commands: Vec::new(),
                    answer: Input::default(),
                    response,
                }));
            }
            AgentEvent::WeatherFetched(result) => {
                self.weather_refreshing = false;
                match result {
                    Ok(report) => self.weather = WeatherState::Ready(report),
                    Err(error) => match &self.weather {
                        // Keep showing the last good conditions if a
                        // background refresh failed.
                        WeatherState::Ready(_) => {
                            self.notify(Tone::Warning, "Could not refresh New York weather.")
                        }
                        _ => self.weather = WeatherState::Unavailable(error),
                    },
                }
            }
        }
    }

    /// (Re)fetch live New York weather in the background. Returns true if
    /// a fetch was started. While a refresh is running the previously
    /// loaded conditions stay on screen.
    pub fn refresh_weather(&mut self) -> bool {
        if matches!(self.weather, WeatherState::Loading) || self.weather_refreshing {
            return false;
        }
        if matches!(self.weather, WeatherState::Ready(_)) {
            self.weather_refreshing = true;
        } else {
            self.weather = WeatherState::Loading;
        }
        spawn_weather_fetch(self.sender.clone());
        true
    }

    fn submit(&mut self) {
        let text = self.composer.text();
        if text.trim().is_empty() {
            return;
        }
        let trimmed = text.trim().to_owned();
        if self.pending_human.is_some() {
            self.remember(text);
            interaction::submit_human(self, &trimmed);
            return;
        }
        let completions = self.completions();
        if !completions.is_empty() {
            let index = self.completion_index % completions.len();
            self.composer.set_text(completions[index].0);
            self.clear_completion();
        }
        let text = self.composer.text();
        let trimmed = text.trim().to_owned();
        if trimmed.starts_with('/') {
            self.remember(text);
            self.handle_command(&trimmed);
            return;
        }
        if self.running {
            self.notify(
                Tone::Warning,
                "The agent is already running. Ctrl+C interrupts it.",
            );
            return;
        }
        self.remember(text.clone());
        self.push(Entry::User(text.clone()));
        self.step = 0;
        self.cost = 0.0;
        self.context_tokens = 0;
        self.prompt_tokens = 0;
        self.cached_tokens = 0;
        self.cache_write_tokens = 0;
        self.skip_initial = true;
        self.running = true;
        self.notify(
            Tone::Dim,
            "Waiting for the LM to respond... Ctrl+C interrupts.",
        );
        let sender = self.sender.clone();
        let login = self
            .login_session
            .as_ref()
            .map(|session| session.config.clone());
        let login_key = login
            .as_ref()
            .and_then(|config| config.get("api_key"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let cancellation = CancellationToken::new();
        self.cancellation = Some(cancellation.clone());
        let launch = agent::Launch {
            options: self.options.clone(),
            mode: self.shared_mode.clone(),
            cancellation,
            thinking: self.thinking,
        };
        let _ = thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_agent(&text, &sender, login, launch)
            }))
            .unwrap_or_else(|_| Err("Agent worker panicked.".into()))
            .map_err(|error| redact_secret(&error, login_key.as_deref().unwrap_or("")));
            let _ = sender.send(AgentEvent::Finished(result));
        });
    }

    fn handle_command(&mut self, text: &str) {
        match text {
            "/help" => self.modal = Some(Modal::Help),
            "/login" => {
                self.modal = Some(Modal::Login(LoginState::Chooser { selected: 0 }));
            }
            "/logout" => {
                self.login_session = None;
                match session::clear() {
                    Ok(()) => {
                        self.model = self
                            .options
                            .model_name
                            .clone()
                            .or_else(|| env::var("MSWEA_MODEL_NAME").ok())
                            .unwrap_or_else(|| "model not configured".into());
                        self.notify(Tone::Success, "Saved login removed.");
                    }
                    Err(error) => self.notify(Tone::Error, error),
                }
            }
            "/thinking" => {
                self.modal = Some(Modal::Thinking {
                    selected: self.thinking.index(),
                });
            }
            "/y" | "/c" | "/u" => {
                let mode = match text {
                    "/y" => Mode::Yolo,
                    "/c" => Mode::Confirm,
                    _ => Mode::Human,
                };
                if self.mode == mode {
                    self.notify(Tone::Warning, format!("Already in {} mode.", mode.label()));
                } else {
                    self.set_mode(mode);
                    self.notify(Tone::Success, format!("Switched to {} mode.", mode.label()));
                }
            }
            "/weather" => {
                if self.refresh_weather() {
                    self.notify(Tone::Dim, "Loading New York weather…");
                } else {
                    self.notify(Tone::Dim, "New York weather is already loading…");
                }
            }
            "/exit" => {
                if self.running {
                    self.notify(
                        Tone::Warning,
                        "Wait for the agent to finish before quitting.",
                    );
                } else {
                    self.quit = true;
                }
            }
            _ => self.notify(
                Tone::Error,
                "Unknown command. Available: /help, /exit, /login, /logout, /weather, /thinking, /y, /c, /u",
            ),
        }
    }

    fn handle_modal(&mut self, key: KeyEvent) {
        match self.modal.take() {
            Some(Modal::Help) => {
                if !matches!(key.code, KeyCode::Enter | KeyCode::Esc | KeyCode::F(1)) {
                    self.modal = Some(Modal::Help);
                }
            }
            Some(Modal::Login(state)) => {
                if let Some(state) = self.handle_login_key(state, key) {
                    self.modal = Some(Modal::Login(state));
                }
            }
            Some(Modal::Approval(state)) => {
                if let Some(modal) = interaction::handle_approval_key(self, state, key) {
                    self.modal = Some(modal);
                }
            }
            Some(Modal::Submission(state)) => {
                if let Some(modal) = interaction::handle_submission_key(self, state, key) {
                    self.modal = Some(modal);
                }
            }
            Some(Modal::Thinking { selected }) => match key.code {
                KeyCode::Up => {
                    self.modal = Some(Modal::Thinking {
                        selected: selected.saturating_sub(1),
                    });
                }
                KeyCode::Down => {
                    self.modal = Some(Modal::Thinking {
                        selected: (selected + 1).min(Thinking::ALL.len() - 1),
                    });
                }
                KeyCode::Enter => {
                    self.thinking = Thinking::ALL[selected];
                    match self.persist_login() {
                        Ok(()) => self.notify(
                            Tone::Success,
                            format!("Thinking effort: {}", self.thinking.label()),
                        ),
                        Err(error) => self.notify(Tone::Warning, error),
                    }
                }
                KeyCode::Esc | KeyCode::F(4) => {}
                _ => self.modal = Some(Modal::Thinking { selected }),
            },
            None => {}
        }
    }

    fn complete(&mut self, reverse: bool) {
        if self.completion_prefix.is_none() {
            self.update_completion();
        }
        let matches = self.completions();
        if matches.is_empty() {
            return;
        }
        let index = self.completion_index % matches.len();
        if self.composer.text() == matches[index].0 {
            self.move_completion(reverse);
        } else {
            self.composer.set_text(matches[index].0);
        }
    }

    fn update_completion(&mut self) {
        let text = self.composer.text();
        if text.starts_with('/') && !text.chars().any(char::is_whitespace) {
            self.completion_prefix = Some(text);
            self.completion_index = 0;
        } else {
            self.clear_completion();
        }
    }

    fn move_completion(&mut self, reverse: bool) -> bool {
        let matches = self.completions();
        if matches.is_empty() {
            return false;
        }
        if reverse {
            self.completion_index = (self.completion_index + matches.len() - 1) % matches.len();
        } else {
            self.completion_index = (self.completion_index + 1) % matches.len();
        }
        let index = self.completion_index % matches.len();
        self.composer.set_text(matches[index].0);
        true
    }

    fn clear_completion(&mut self) {
        self.completion_prefix = None;
        self.completion_index = 0;
    }

    fn remember(&mut self, text: String) {
        self.history.push(text);
        self.history_index = None;
        self.composer.clear();
        self.clear_completion();
    }

    fn history_previous(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let index = match self.history_index {
            None => self.history.len() - 1,
            Some(0) => 0,
            Some(index) => index - 1,
        };
        self.history_index = Some(index);
        self.composer.set_text(&self.history[index]);
        self.clear_completion();
    }

    fn history_next(&mut self) {
        let Some(index) = self.history_index else {
            return;
        };
        if index + 1 < self.history.len() {
            self.history_index = Some(index + 1);
            self.composer.set_text(&self.history[index + 1]);
        } else {
            self.history_index = None;
            self.composer.clear();
        }
        self.clear_completion();
    }

    fn interrupt(&mut self) {
        if self.running {
            if let Some(cancellation) = &self.cancellation {
                cancellation.cancel();
            }
            if let Some(response) = self.pending_human.take() {
                let _ = response.send(InteractionResponse::Cancel);
            }
            match self.modal.take() {
                Some(Modal::Approval(state) | Modal::Submission(state)) => {
                    let _ = state.response.send(InteractionResponse::Cancel);
                }
                modal => self.modal = modal,
            }
            self.notify(Tone::Warning, "Interrupt requested; stopping the agent...");
        } else {
            self.composer.clear();
            self.notify(Tone::Dim, "Input cleared. Ctrl+D quits when idle.");
        }
    }

    fn push_message(&mut self, message: Json) {
        let role = message_role(&message);
        let content = get_content_string(&message);
        let is_response = message.get("object").and_then(Value::as_str) == Some("response");
        if role == "assistant" || is_response {
            let actions = message
                .pointer("/extra/actions")
                .and_then(Value::as_array)
                .map(|actions| {
                    actions
                        .iter()
                        .filter_map(|action| action.get("command").and_then(Value::as_str))
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            self.push(Entry::Assistant {
                reasoning: message_reasoning(&message),
                text: content,
                actions,
            });
            return;
        }
        if matches!(role, "tool" | "function_call_output")
            || message.pointer("/extra/returncode").is_some()
        {
            let output = message
                .pointer("/extra/raw_output")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or(content);
            let code = message
                .pointer("/extra/returncode")
                .and_then(Value::as_i64)
                .map(|code| code as i32);
            self.push(Entry::Tool { code, output });
            return;
        }
        if role == "exit" {
            let status = message
                .pointer("/extra/exit_status")
                .and_then(Value::as_str)
                .unwrap_or("exit");
            self.push(Entry::System(format!("{status}: {content}")));
            return;
        }
        if role == "system"
            || message.pointer("/extra/compaction").is_some()
            || message.pointer("/extra/interrupt_type").is_some()
        {
            self.push(Entry::System(content));
            return;
        }
        self.push(Entry::User(content));
    }

    fn push(&mut self, entry: Entry) {
        self.entries.push(entry);
        self.follow = true;
    }

    fn notify(&mut self, tone: Tone, text: impl Into<String>) {
        self.notice = Some(Notice {
            tone,
            text: text.into(),
        });
    }
}

fn spawn_weather_fetch(sender: Sender<AgentEvent>) {
    let _ = thread::spawn(move || {
        let _ = sender.send(AgentEvent::WeatherFetched(fetch_new_york_weather()));
    });
}
