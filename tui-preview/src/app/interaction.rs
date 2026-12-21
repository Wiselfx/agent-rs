use super::input::{Edit, Input, edit_input};
use super::{AgentEvent, App, Modal, Tone};
use crate::args::Mode;
use mini_swe_agent::{
    Json,
    agents::DefaultAgent,
    control::{CancellationToken, cancellation_error, user_interruption},
    error::MiniError,
};
use serde_json::json;
use std::{
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

pub enum InteractionResponse {
    Approve,
    Reject(String),
    Command(String),
    Mode(Mode),
    Cancel,
}

pub struct ApprovalState {
    pub commands: Vec<String>,
    pub answer: Input,
    pub response: mpsc::Sender<InteractionResponse>,
}

pub fn install_hooks(
    agent: &mut DefaultAgent,
    sender: mpsc::Sender<AgentEvent>,
    mode: Arc<Mutex<Mode>>,
    cancellation: CancellationToken,
    whitelist: Vec<String>,
    confirm_exit: bool,
) {
    let query_sender = sender.clone();
    let query_mode = mode.clone();
    let query_cancellation = cancellation.clone();
    agent.set_query_hook(move || {
        if query_cancellation.is_cancelled() {
            return Err(cancellation_error());
        }
        query_sender
            .send(AgentEvent::Thinking)
            .map_err(|_| MiniError::other("TUI interaction channel closed"))?;
        if current_mode(&query_mode) != Mode::Human {
            return Ok(None);
        }
        let (response, receiver) = mpsc::channel();
        query_sender
            .send(AgentEvent::HumanInput { response })
            .map_err(|_| MiniError::other("TUI interaction channel closed"))?;
        loop {
            if query_cancellation.is_cancelled() {
                return Err(cancellation_error());
            }
            match receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(InteractionResponse::Command(command)) => {
                    return Ok(Some(human_message(command)));
                }
                Ok(InteractionResponse::Mode(new_mode)) => {
                    *lock_mode(&query_mode) = new_mode;
                    return Ok(None);
                }
                Ok(InteractionResponse::Cancel) => return Err(cancellation_error()),
                Ok(InteractionResponse::Reject(message)) => {
                    return Err(user_interruption(message, false));
                }
                Ok(InteractionResponse::Approve) => return Ok(None),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(MiniError::other("TUI interaction channel closed"));
                }
            }
        }
    });

    if confirm_exit {
        let submit_sender = sender.clone();
        let submit_mode = mode.clone();
        let submit_cancellation = cancellation.clone();
        agent.set_submit_hook(move || {
            if submit_cancellation.is_cancelled() {
                return Err(cancellation_error());
            }
            let (response, receiver) = mpsc::channel();
            submit_sender
                .send(AgentEvent::Submission { response })
                .map_err(|_| MiniError::other("TUI interaction channel closed"))?;
            loop {
                if submit_cancellation.is_cancelled() {
                    return Err(cancellation_error());
                }
                match receiver.recv_timeout(Duration::from_millis(50)) {
                    Ok(InteractionResponse::Approve) => return Ok(()),
                    Ok(InteractionResponse::Reject(message)) => {
                        return Err(user_interruption(message, false));
                    }
                    Ok(InteractionResponse::Mode(new_mode)) => {
                        *lock_mode(&submit_mode) = new_mode;
                        return Err(user_interruption(
                            format!("Switched to {} mode.", new_mode.label()),
                            false,
                        ));
                    }
                    Ok(InteractionResponse::Command(command)) => {
                        return Err(user_interruption(
                            format!("The user added a new task: {command}"),
                            false,
                        ));
                    }
                    Ok(InteractionResponse::Cancel) => return Err(cancellation_error()),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(MiniError::other("TUI interaction channel closed"));
                    }
                }
            }
        });
    }

    let action_cancellation = cancellation;
    agent.set_action_hook(move |actions| {
        if action_cancellation.is_cancelled() {
            return Err(cancellation_error());
        }
        let commands = commands(actions);
        if commands.is_empty()
            || current_mode(&mode) != Mode::Confirm
            || commands
                .iter()
                .all(|command| whitelisted(command, &whitelist))
        {
            return Ok(());
        }
        let (response, receiver) = mpsc::channel();
        sender
            .send(AgentEvent::Approval { commands, response })
            .map_err(|_| MiniError::other("TUI interaction channel closed"))?;
        loop {
            if action_cancellation.is_cancelled() {
                return Err(cancellation_error());
            }
            match receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(InteractionResponse::Approve) => return Ok(()),
                Ok(InteractionResponse::Reject(message)) => {
                    return Err(user_interruption(message, false));
                }
                Ok(InteractionResponse::Mode(new_mode)) => {
                    *lock_mode(&mode) = new_mode;
                    return Err(user_interruption(
                        format!(
                            "Commands not executed. Switching to {} mode",
                            new_mode.label()
                        ),
                        false,
                    ));
                }
                Ok(InteractionResponse::Cancel) => return Err(cancellation_error()),
                Ok(InteractionResponse::Command(command)) => {
                    return Err(user_interruption(command, false));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(MiniError::other("TUI interaction channel closed"));
                }
            }
        }
    });
}

pub(super) fn handle_approval_key(
    app: &mut App,
    state: ApprovalState,
    key: crossterm::event::KeyEvent,
) -> Option<Modal> {
    handle_interaction_key(app, state, key, false)
}

pub(super) fn handle_submission_key(
    app: &mut App,
    state: ApprovalState,
    key: crossterm::event::KeyEvent,
) -> Option<Modal> {
    match handle_interaction_key(app, state, key, true) {
        Some(Modal::Approval(state)) => Some(Modal::Submission(state)),
        other => other,
    }
}

fn handle_interaction_key(
    app: &mut App,
    mut state: ApprovalState,
    key: crossterm::event::KeyEvent,
    submission: bool,
) -> Option<Modal> {
    match edit_input(&mut state.answer, key) {
        Edit::Submit => {
            let answer = state.answer.text().trim().to_owned();
            match answer.as_str() {
                "" | "/y" => {
                    if answer == "/y" {
                        app.set_mode(Mode::Yolo);
                    }
                    let _ = state.response.send(InteractionResponse::Approve);
                }
                "/u" => {
                    app.set_mode(Mode::Human);
                    let _ = state.response.send(InteractionResponse::Mode(Mode::Human));
                }
                "/c" => {
                    app.set_mode(Mode::Confirm);
                    let _ = state
                        .response
                        .send(InteractionResponse::Mode(Mode::Confirm));
                }
                _ => {
                    let message = if submission {
                        format!("The user added a new task: {answer}")
                    } else {
                        answer
                    };
                    let _ = state.response.send(InteractionResponse::Reject(message));
                }
            }
            None
        }
        Edit::Cancel => {
            let message = if submission {
                "Submission dismissed by user"
            } else {
                "Action rejected by user"
            };
            let _ = state
                .response
                .send(InteractionResponse::Reject(message.to_owned()));
            None
        }
        Edit::Interrupt => {
            let _ = state.response.send(InteractionResponse::Cancel);
            None
        }
        _ => Some(Modal::Approval(state)),
    }
}

pub(super) fn submit_human(app: &mut App, text: &str) {
    let Some(response) = app.pending_human.take() else {
        return;
    };
    let mode = match text {
        "/y" => Some(Mode::Yolo),
        "/c" => Some(Mode::Confirm),
        "/u" => Some(Mode::Human),
        _ => None,
    };
    if let Some(mode) = mode {
        app.set_mode(mode);
        let _ = response.send(InteractionResponse::Mode(mode));
        app.notify(Tone::Success, format!("Switched to {} mode.", mode.label()));
    } else {
        let _ = response.send(InteractionResponse::Command(text.to_owned()));
    }
}

fn human_message(command: String) -> Json {
    json!({
        "role": "user",
        "content": format!("User command: \n```bash\n{command}\n```"),
        "extra": {"actions": [{"command": command}]}
    })
}

fn commands(actions: &[Json]) -> Vec<String> {
    actions
        .iter()
        .filter_map(|action| action.get("command").and_then(Json::as_str))
        .map(str::to_owned)
        .collect()
}

fn whitelisted(command: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|pattern| {
        regex::Regex::new(pattern)
            .ok()
            .is_some_and(|regex| regex.is_match(command))
    })
}

fn current_mode(mode: &Arc<Mutex<Mode>>) -> Mode {
    *lock_mode(mode)
}

fn lock_mode(mode: &Arc<Mutex<Mode>>) -> std::sync::MutexGuard<'_, Mode> {
    mode.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
