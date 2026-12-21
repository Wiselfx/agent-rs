use crate::{Json, Map, Result};
use serde::Serialize;
use serde_json::json;

#[derive(Debug, Clone, Serialize)]
pub struct CommandOutput {
    pub output: String,
    pub returncode: i64,
    pub exception_info: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map>,
}

impl CommandOutput {
    pub fn success(output: String, returncode: i64) -> Self {
        Self {
            output,
            returncode,
            exception_info: String::new(),
            extra: None,
        }
    }

    pub fn failure(output: String, error: impl std::fmt::Display, exception_type: &str) -> Self {
        let text = error.to_string();
        Self {
            output,
            returncode: -1,
            exception_info: format!("An error occurred while executing the command: {text}"),
            extra: Some(Map::from_iter([
                ("exception_type".into(), json!(exception_type)),
                ("exception".into(), json!(text)),
            ])),
        }
    }

    pub fn to_json(&self) -> Json {
        serde_json::to_value(self).unwrap_or_else(|_| json!({}))
    }
}

pub fn check_finished(output: &CommandOutput) -> Result<()> {
    if output.returncode != 0 {
        return Ok(());
    }
    let trimmed = py_trim_start(output.output.as_str());
    if let Some((line, rest)) = split_first_line(trimmed) {
        // Upstream: `lines = output.lstrip().splitlines(keepends=True)`; submit
        // when `lines[0].strip() == "COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT"`.
        if py_trim(line) == "COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT" {
            return Err(crate::error::MiniError::submitted(rest.to_owned()));
        }
    }
    Ok(())
}

/// Python's str whitespace: unicode whitespace plus \x1c-\x1f, \x85, \u2028/9.
fn is_py_whitespace(character: char) -> bool {
    character.is_whitespace()
        || matches!(
            character,
            '\u{1c}'..='\u{1f}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
}

fn py_trim_start(text: &str) -> &str {
    text.trim_start_matches(is_py_whitespace)
}

fn py_trim(text: &str) -> &str {
    text.trim_matches(is_py_whitespace)
}

/// First line with its terminator (Python `splitlines(keepends=True)` boundary
/// set) and the remainder after it.
fn split_first_line(text: &str) -> Option<(&str, &str)> {
    for (index, character) in text.char_indices() {
        let boundary = matches!(
            character,
            '\n' | '\r'
                | '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if !boundary {
            continue;
        }
        let end = match character {
            '\r' if text[index + 1..].starts_with('\n') => index + 2,
            _ => index + character.len_utf8(),
        };
        return Some((&text[..end], &text[end..]));
    }
    Some((text, ""))
}

#[cfg(unix)]
pub fn kill_process_group(pid: u32) {
    unsafe {
        libc::kill(-(pid as i32), libc::SIGKILL);
    }
}

#[cfg(windows)]
pub fn kill_process_group(_pid: u32) {}
