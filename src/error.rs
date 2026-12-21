use crate::{Json, Result};
use serde_json::json;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Format,
    Submitted,
    Limits,
    Time,
    Interrupt,
    Other,
}

#[derive(Debug)]
pub struct MiniError {
    pub kind: ErrorKind,
    pub messages: Vec<Json>,
    pub source: Option<anyhow::Error>,
    /// Explicit upstream exception type name (e.g. "ValueError", "KeyError");
    /// overrides the kind-based name when set.
    pub name: Option<String>,
}

impl MiniError {
    pub fn new(kind: ErrorKind, message: Json) -> Self {
        Self {
            kind,
            messages: vec![message],
            source: None,
            name: None,
        }
    }

    /// An uncaught-exception style error with an explicit type name.
    pub fn typed(name: &str, message: impl fmt::Display) -> Self {
        Self {
            kind: ErrorKind::Other,
            messages: vec![],
            source: Some(anyhow::anyhow!(message.to_string())),
            name: Some(name.to_owned()),
        }
    }

    pub fn other(message: impl fmt::Display) -> Self {
        Self {
            kind: ErrorKind::Other,
            messages: vec![],
            source: Some(anyhow::anyhow!(message.to_string())),
            name: None,
        }
    }

    pub fn from_source(source: anyhow::Error) -> Self {
        Self {
            kind: ErrorKind::Other,
            messages: vec![],
            source: Some(source),
            name: None,
        }
    }

    pub fn exit(status: &str) -> Self {
        let kind = match status {
            "LimitsExceeded" => ErrorKind::Limits,
            "TimeExceeded" => ErrorKind::Time,
            "UserInterruption" => ErrorKind::Interrupt,
            _ => ErrorKind::Other,
        };
        Self::new(
            kind,
            json!({
                "role": "exit", "content": status,
                "extra": {"exit_status": status, "submission": ""}
            }),
        )
    }

    pub fn submitted(submission: String) -> Self {
        Self::new(
            ErrorKind::Submitted,
            json!({
                "role": "exit", "content": submission,
                "extra": {"exit_status": "Submitted", "submission": submission}
            }),
        )
    }

    pub fn type_name(&self) -> String {
        if let Some(name) = &self.name {
            return name.clone();
        }
        self.kind_name().to_owned()
    }

    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            ErrorKind::Format => "FormatError",
            ErrorKind::Submitted => "Submitted",
            ErrorKind::Limits => "LimitsExceeded",
            ErrorKind::Time => "TimeExceeded",
            ErrorKind::Interrupt => "UserInterruption",
            ErrorKind::Other => "Error",
        }
    }
}

impl fmt::Display for MiniError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(source) = &self.source {
            source.fmt(f)
        } else {
            write!(f, "{}", self.type_name())
        }
    }
}

impl std::error::Error for MiniError {}

impl From<anyhow::Error> for MiniError {
    fn from(value: anyhow::Error) -> Self {
        Self::from_source(value)
    }
}
impl From<std::io::Error> for MiniError {
    fn from(value: std::io::Error) -> Self {
        let mut error = Self::from_source(value.into());
        error.name = Some("OSError".to_owned());
        error
    }
}
impl From<serde_json::Error> for MiniError {
    fn from(value: serde_json::Error) -> Self {
        Self::from_source(value.into())
    }
}
impl From<serde_yaml::Error> for MiniError {
    fn from(value: serde_yaml::Error) -> Self {
        Self::from_source(value.into())
    }
}
impl From<reqwest::Error> for MiniError {
    fn from(value: reqwest::Error) -> Self {
        Self::from_source(value.into())
    }
}
impl From<minijinja::Error> for MiniError {
    fn from(value: minijinja::Error) -> Self {
        let mut error = Self::from_source(value.into());
        error.name = Some("TemplateError".to_owned());
        error
    }
}
impl From<regex::Error> for MiniError {
    fn from(value: regex::Error) -> Self {
        Self::from_source(value.into())
    }
}

pub fn context(message: &str) -> MiniError {
    MiniError::other(message)
}
pub fn value_error(message: impl fmt::Display) -> MiniError {
    MiniError::typed("ValueError", message)
}
pub fn ensure(condition: bool, message: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(value_error(message))
    }
}
