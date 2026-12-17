//! fx-style transcript presentation: messages in, terminal lines out.
//!
//! The compact view mirrors fx's inline transcript: one row per tool call with
//! a grouped `●`/`├`/`└` shape, a phase marker instead of reasoning text, and no
//! successful command output. [`MessageView::show_observations`] is the full
//! detail view, as fx's Ctrl+O page.
//!
//! Rendering is pure and append-only: nothing here rewrites a line that was
//! already printed.

use super::MessageView;
use crate::{
    Json,
    content::{get_content_string, message_extra, message_role},
    style,
};
use serde_json::Value;

pub struct Transcript {
    width: usize,
}

impl Transcript {
    pub fn new(width: usize) -> Self {
        Self {
            width: width.max(20),
        }
    }

    pub fn render(&self, messages: &[Json], view: &MessageView) -> Vec<String> {
        let mut out = Vec::new();
        for message in messages {
            self.message(message, view, &mut out);
        }
        out
    }

    fn message(&self, message: &Json, view: &MessageView, out: &mut Vec<String>) {
        let role = message_role(message);
        let content = get_content_string(message);
        match role {
            "assistant" => self.assistant(message, &content, view, out),
            "tool" => self.tool(message, &content, view, out),
            "system" => {
                if view.show_observations {
                    block(out, "System", &content);
                }
            }
            "user" if !view.show_observations => {
                if let Some(first) = first_line(&content) {
                    out.push(format!("{} {}", style::marker("┃"), self.clip(&first, 4)));
                }
            }
            role => block(out, &capitalize(role), &content),
        }
    }

    fn assistant(&self, message: &Json, content: &str, view: &MessageView, out: &mut Vec<String>) {
        let reasoning = message_reasoning(message);
        if !reasoning.is_empty() {
            if view.show_observations {
                out.push(style::dim_italic(&reasoning));
            } else {
                out.push(thinking_row(&reasoning));
            }
        }
        if view.show_observations {
            if !content.trim().is_empty() {
                out.push(content.to_owned());
            }
            return;
        }
        let text = message_text(message);
        if !text.is_empty() {
            out.push(text);
        }
        if view.show_tool_calls {
            self.tool_call_rows(message, out);
        }
    }

    fn tool(&self, message: &Json, content: &str, view: &MessageView, out: &mut Vec<String>) {
        if view.show_observations {
            block(out, "Tool", content);
            return;
        }
        if let Some(row) = self.observation_row(message) {
            out.push(row);
        }
    }

    fn tool_call_rows(&self, message: &Json, out: &mut Vec<String>) {
        let actions = message
            .pointer("/extra/actions")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if actions.is_empty() {
            return;
        }
        if actions.len() > 1 {
            out.push(style::dim(format!("● Ran {} commands", actions.len())));
        }
        for (index, action) in actions.iter().enumerate() {
            let command = action.get("command").and_then(Value::as_str).unwrap_or("");
            let mut lines = command.lines().filter(|line| !line.trim().is_empty());
            let first = lines.next().unwrap_or("").trim();
            let more = lines.count();
            let mark = match (actions.len(), index + 1 == actions.len()) {
                (1, _) => "●",
                (_, true) => "└",
                _ => "├",
            };
            let mut row = format!(
                "{mark} {}",
                style::dim(format!("Ran {}", self.clip(first, 8)))
            );
            if more > 0 {
                row.push_str(&style::dim(format!(" … +{}", lines_word(more))));
            }
            out.push(row);
        }
    }

    fn observation_row(&self, message: &Json) -> Option<String> {
        let extra = message_extra(message);
        let code = extra.get("returncode").and_then(Value::as_i64);
        let output = extra
            .get("raw_output")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| get_content_string(message));
        let mut lines = output.lines().filter(|line| !line.trim().is_empty());
        let first = lines.next().map(|line| line.trim().to_owned());
        let total = lines.count() + usize::from(first.is_some());
        let mut row = format!("  {}", style::dim("⎿"));
        match code {
            Some(0) | None => {
                row.push(' ');
                row.push_str(&self.clip(first.as_deref()?, 8));
            }
            Some(code) if code != -1 => {
                row.push(' ');
                row.push_str(&style::red(format!("exit {code}")));
                if let Some(first) = first.as_deref() {
                    row.push_str(" · ");
                    row.push_str(&self.clip(first, 8));
                }
            }
            _ => {
                row.push(' ');
                row.push_str(&style::dim("not executed"));
            }
        }
        if total > 1 {
            row.push_str(&style::dim(format!(" · {}", lines_word(total))));
        }
        Some(row)
    }

    fn clip(&self, text: &str, prefix: usize) -> String {
        shorten(text, self.width.saturating_sub(prefix).max(8))
    }
}

fn block(out: &mut Vec<String>, title: &str, content: &str) {
    out.push(String::new());
    out.push(style::bold_green(format!("{title}:")));
    if !content.trim().is_empty() {
        out.extend(content.lines().map(str::to_owned));
    }
}

fn thinking_row(reasoning: &str) -> String {
    let lines = reasoning
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count();
    format!(
        "{} {}",
        style::dim("✻ thinking"),
        style::dim(format!("· {}", lines_word(lines)))
    )
}

fn lines_word(count: usize) -> String {
    if count == 1 {
        "1 line".to_owned()
    } else {
        format!("{count} lines")
    }
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .map(|line| line.trim().to_owned())
}

/// The reply text alone, without tool calls folded in (unlike `get_content_string`).
fn message_text(message: &Json) -> String {
    match message.get("content") {
        Some(Value::String(text)) => text.trim().to_owned(),
        Some(Value::Array(items)) => items
            .iter()
            .filter(|item| {
                item.get("type")
                    .and_then(Value::as_str)
                    .is_none_or(|kind| kind == "text")
            })
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
            .trim()
            .to_owned(),
        _ => String::new(),
    }
}

/// The model's thinking, from whichever field the provider used.
fn message_reasoning(message: &Json) -> String {
    for key in ["reasoning_content", "reasoning", "thinking"] {
        let text = match message.get(key) {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|item| {
                    item.get("thinking")
                        .or_else(|| item.get("text"))
                        .and_then(Value::as_str)
                })
                .collect::<String>(),
            Some(Value::Object(object)) => object
                .get("text")
                .or_else(|| object.get("content"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            _ => String::new(),
        };
        if !text.trim().is_empty() {
            return text.trim().to_owned();
        }
    }
    String::new()
}

/// Keep one pathological line (a minified bundle, a huge JSON blob) from filling the screen.
pub fn shorten(line: &str, limit: usize) -> String {
    if line.chars().count() <= limit {
        return line.to_owned();
    }
    let mut short = line
        .chars()
        .take(limit.saturating_sub(1))
        .collect::<String>();
    short.push('…');
    short
}

fn capitalize(role: &str) -> String {
    let mut chars = role.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn render(messages: &[Json], expanded: bool) -> Vec<String> {
        let view = MessageView {
            show_observations: expanded,
            show_tool_calls: true,
        };
        Transcript::new(80)
            .render(messages, &view)
            .into_iter()
            .map(|line| strip(&line))
            .collect()
    }

    fn strip(line: &str) -> String {
        let mut out = String::new();
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                for next in chars.by_ref() {
                    if next == 'm' {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn compact_rows_squash_thinking_commands_and_results() {
        let messages = vec![
            json!({"role":"assistant","content":"ok","reasoning_content":"one\ntwo","extra":{"actions":[{"command":"echo a"},{"command":"echo b\necho c"}]}}),
            json!({"role":"tool","content":"<returncode>0</returncode>","extra":{"returncode":0,"raw_output":"a\n"}}),
        ];
        assert_eq!(
            render(&messages, false),
            vec![
                "✻ thinking · 2 lines",
                "ok",
                "● Ran 2 commands",
                "├ Ran echo a",
                "└ Ran echo b … +1 line",
                "  ⎿ a",
            ]
        );
    }

    #[test]
    fn expanded_view_keeps_the_full_text() {
        let messages = vec![
            json!({"role":"system","content":"rules"}),
            json!({"role":"assistant","content":"ok","reasoning_content":"why","extra":{"actions":[{"command":"echo a"}]}}),
            json!({"role":"tool","content":"out","extra":{"returncode":1,"raw_output":"boom"}}),
        ];
        assert_eq!(
            render(&messages, true),
            vec!["", "System:", "rules", "why", "ok", "", "Tool:", "out"]
        );
    }
}
