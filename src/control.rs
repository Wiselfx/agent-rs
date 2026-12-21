use crate::error::{ErrorKind, MiniError};
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug)]
pub struct CancellationToken {
    cancelled: Arc<AtomicBool>,
}

impl CancellationToken {
    pub fn new() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

pub fn cancellation_error() -> MiniError {
    user_interruption("Interrupted by user", true)
}

pub fn user_interruption(content: impl Into<String>, exit: bool) -> MiniError {
    let content = content.into();
    let role = if exit { "exit" } else { "user" };
    MiniError::new(
        ErrorKind::Interrupt,
        json!({
            "role": role,
            "content": content,
            "extra": {
                "exit_status": if exit { "UserInterruption" } else { "" },
                "interrupt_type": "UserInterruption",
                "submission": ""
            }
        }),
    )
}
