use crate::{Json, content::without_extra};
use serde_json::json;

pub const N_PRESERVED_MESSAGES: usize = 2;
pub const DEFAULT_PROMPT_TEMPLATE: &str = "Your context window is almost full, so the conversation so far will be replaced by a summary that you write now.\nWrite a detailed summary that allows you to continue working on the task without repeating any work that has already been done. It should be detailed enough to answer specific questions about what you did, what you found out, and why.\n\nOrganize your summary into these sections:\n\n1. Task: what you were asked to do, including all requirements and constraints.\n2. Approach: your overall plan and how you have gone about it so far.\n3. Key decisions: important choices you made, alternatives you considered, and why you rejected them.\n4. Files: every file you created, modified, or inspected (with full paths) and what changed in each.\n5. Code details: relevant functions, classes, variables, and commands, and what they do.\n6. Important outputs: command outputs, test results, and other observations you will need later.\n7. Errors: problems you ran into and how you resolved them (or that they are still unresolved).\n8. Current state and next steps: where you are now, what remains to be done, and what to do next.\n\nRespond with the summary only. Do not call any tools.";
pub const DEFAULT_SUMMARY_TEMPLATE: &str = "[Context compaction] Your earlier work on this task was replaced by the summary below to free up context space. The task description above still applies, and the state of the environment (files, installed packages, etc.) is unchanged. Continue working on the task from where you left off.\n\n<summary>\n{{ summary }}\n</summary>";

pub fn is_assistant_message(message: &Json) -> bool {
    message.get("role").and_then(Json::as_str) == Some("assistant")
        || message.get("object").and_then(Json::as_str) == Some("response")
}

pub fn get_total_tokens(message: &Json) -> Option<u64> {
    let response = if message.get("object").and_then(Json::as_str) == Some("response") {
        message
    } else {
        message.pointer("/extra/response")?
    };
    let tokens = response.get("usage")?.get("total_tokens")?;
    tokens.as_u64().or_else(|| {
        tokens
            .as_f64()
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(|value| value as u64)
    })
}

fn push_python_string(output: &mut String, text: &str) {
    output.push('"');
    for character in text.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{08}' => output.push_str("\\b"),
            '\u{09}' => output.push_str("\\t"),
            '\u{0a}' => output.push_str("\\n"),
            '\u{0c}' => output.push_str("\\f"),
            '\u{0d}' => output.push_str("\\r"),
            c if c <= '\u{1f}' => output.push_str(&format!("\\u{:04x}", c as u32)),
            c if c.is_ascii() => output.push(c),
            c => {
                let value = c as u32;
                if value <= 0xffff {
                    output.push_str(&format!("\\u{value:04x}"));
                } else {
                    let value = value - 0x10000;
                    output.push_str(&format!(
                        "\\u{:04x}\\u{:04x}",
                        0xd800 + (value >> 10),
                        0xdc00 + (value & 0x3ff)
                    ));
                }
            }
        }
    }
    output.push('"');
}

fn push_python_json(output: &mut String, value: &Json) {
    match value {
        Json::Null => output.push_str("null"),
        Json::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
        Json::Number(value) => output.push_str(&value.to_string()),
        Json::String(value) => push_python_string(output, value),
        Json::Array(values) => {
            output.push('[');
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                push_python_json(output, value);
            }
            output.push(']');
        }
        Json::Object(values) => {
            output.push('{');
            for (index, (key, value)) in values.iter().enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                push_python_string(output, key);
                output.push_str(": ");
                push_python_json(output, value);
            }
            output.push('}');
        }
    }
}

pub fn estimate_message_tokens(message: &Json) -> usize {
    let payload = if message.get("object").and_then(Json::as_str) == Some("response") {
        message.get("output").cloned().unwrap_or_else(|| json!([]))
    } else {
        without_extra(message)
    };
    let payload = if payload.is_object() {
        without_extra(&payload)
    } else {
        payload
    };
    let mut serialized = String::new();
    push_python_json(&mut serialized, &payload);
    serialized.len() / 4
}

pub fn estimate_tokens(messages: &[Json]) -> usize {
    messages.iter().map(estimate_message_tokens).sum()
}

pub fn context_tokens(messages: &[Json]) -> Option<usize> {
    for index in (0..messages.len()).rev() {
        if is_assistant_message(&messages[index]) {
            let tokens = get_total_tokens(&messages[index])? as usize;
            return Some(tokens + estimate_tokens(&messages[index + 1..]));
        }
    }
    None
}

pub fn find_truncation_start(
    messages: &[Json],
    start: usize,
    budget_tokens: usize,
) -> Option<usize> {
    let start = start.max(N_PRESERVED_MESSAGES);
    let candidates: Vec<usize> = (start..messages.len())
        .filter(|&index| is_assistant_message(&messages[index]))
        .collect();
    let mut cut = *candidates.last()?;
    let mut kept_tokens = estimate_tokens(&messages[cut..]);
    for index in (0..candidates.len() - 1).rev() {
        let previous = candidates[index];
        let current = candidates[index + 1];
        kept_tokens += estimate_tokens(&messages[previous..current]);
        if kept_tokens > budget_tokens {
            break;
        }
        cut = previous;
    }
    (cut > start).then_some(cut)
}
