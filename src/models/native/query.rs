use super::anthropic::{anthropic_request, anthropic_response_to_openai};
use super::{NativeModel, Provider, Style, Transport};
use crate::{
    Json, Map, Result,
    control::cancellation_error,
    error::value_error,
    models::actions::{
        bash_tool, bash_tool_response, parse_regex_actions, parse_response_actions,
        parse_toolcall_actions, prepare_messages, prepare_response_messages,
        response_finish_reason,
    },
};
use serde_json::{Value, json};
use std::{env, sync::mpsc, thread, time::Duration};

impl NativeModel {
    fn send_request(&self, url: &str, body: &Json) -> Result<(reqwest::StatusCode, String)> {
        if self
            .cancellation
            .as_ref()
            .is_some_and(|token| token.is_cancelled())
        {
            return Err(cancellation_error());
        }
        let request = self.request_builder(url, body).build()?;
        let client = self.client.clone();
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = client.execute(request).and_then(|response| {
                let status = response.status();
                response.text().map(|text| (status, text))
            });
            let _ = sender.send(result);
        });
        loop {
            if self
                .cancellation
                .as_ref()
                .is_some_and(|token| token.is_cancelled())
            {
                return Err(cancellation_error());
            }
            match receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(result) => return Ok(result?),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(value_error("Request worker stopped"));
                }
            }
        }
    }

    fn query_once(&self, messages: &[Json], tool_free: bool) -> Result<Json> {
        let (url, transport, api_model) = self.endpoint()?;
        let mut kwargs = self.payload_kwargs();
        let api_base = kwargs.remove("api_base");
        let _ = api_base;
        kwargs.remove("drop_params");
        kwargs.remove("custom_llm_provider");
        kwargs.remove("litellm_session_id");
        kwargs.remove("api_key");
        kwargs.remove("timeout");
        if tool_free && self.style != Style::Textbased {
            let tool_choice = if transport == Transport::Anthropic {
                json!({"type":"none"})
            } else {
                json!("none")
            };
            kwargs.insert("tool_choice".into(), tool_choice);
        }
        let prepared = if self.style == Style::Response {
            prepare_response_messages(messages)
        } else {
            prepare_messages(messages, self.cache_mode())?
        };
        let body = if transport == Transport::Anthropic {
            anthropic_request(
                &api_model,
                &prepared,
                if self.style == Style::Response {
                    bash_tool_response()
                } else {
                    bash_tool()
                },
                &kwargs,
            )?
        } else if self.style == Style::Response {
            let mut body = Map::from_iter([
                ("model".into(), json!(api_model)),
                ("input".into(), json!(prepared)),
                ("tools".into(), json!([bash_tool_response()])),
            ]);
            body.extend(kwargs);
            Value::Object(body)
        } else {
            let mut body = Map::from_iter([
                ("model".into(), json!(api_model)),
                ("messages".into(), json!(prepared)),
            ]);
            if self.style == Style::Toolcall {
                body.insert("tools".into(), json!([bash_tool()]));
            }
            if self.provider == Provider::OpenRouter {
                body.insert("usage".into(), json!({"include":true}));
            }
            body.extend(kwargs);
            Value::Object(body)
        };
        let (status, text) = self.send_request(&url, &body)?;
        if !status.is_success() {
            let hint = if status.as_u16() == 401 {
                " You can permanently set your API key with `KEY=VALUE` in ~/.config/mini-swe-agent/.env."
            } else {
                ""
            };
            return Err(value_error(format!(
                "HTTP {}: {text}{hint}",
                status.as_u16()
            )));
        }
        let mut response: Json = serde_json::from_str(&text)
            .map_err(|e| value_error(format!("Invalid JSON response: {e}: {text}")))?;
        if transport == Transport::Anthropic {
            response = anthropic_response_to_openai(response);
        }
        Ok(response)
    }

    pub(super) fn query_with_retry(&self, messages: &[Json], tool_free: bool) -> Result<Json> {
        let attempts = env::var("MSWEA_MODEL_RETRY_STOP_AFTER_ATTEMPT")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(10)
            .max(1);
        let mut last = None;
        for attempt in 0..attempts {
            if self
                .cancellation
                .as_ref()
                .is_some_and(|token| token.is_cancelled())
            {
                return Err(cancellation_error());
            }
            match self.query_once(messages, tool_free) {
                Ok(response) => return Ok(response),
                Err(error) => {
                    let text = error.to_string();
                    if text.contains("HTTP 401")
                        || text.contains("HTTP 404")
                        || text.contains("HTTP 403")
                        || text.contains("context") && text.contains("exceed")
                    {
                        return Err(error);
                    }
                    if attempt + 1 == attempts {
                        return Err(error);
                    }
                    let wait = (4u64 * 2u64.pow((attempt.min(4)) as u32).min(60)).max(4);
                    for _ in 0..wait.saturating_mul(20) {
                        if self
                            .cancellation
                            .as_ref()
                            .is_some_and(|token| token.is_cancelled())
                        {
                            return Err(cancellation_error());
                        }
                        thread::sleep(Duration::from_millis(50));
                    }
                    last = Some(error);
                }
            }
        }
        Err(last.unwrap_or_else(|| value_error("Model query failed")))
    }

    pub(super) fn parse_actions(&self, response: &Json) -> Result<Vec<Json>> {
        let finish = response
            .pointer("/choices/0/finish_reason")
            .cloned()
            .unwrap_or(Value::Null);
        match self.style {
            Style::Toolcall => {
                let calls = response
                    .pointer("/choices/0/message/tool_calls")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                parse_toolcall_actions(calls, self.format_error_template(), Some(&finish))
            }
            Style::Textbased => {
                let content = response
                    .pointer("/choices/0/message/content")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let regex = self
                    .config
                    .get("action_regex")
                    .and_then(Value::as_str)
                    .unwrap_or(r"```mswea_bash_command\s*\n(.*?)\n```");
                parse_regex_actions(content, regex, self.format_error_template(), Some(&finish))
            }
            Style::Response => {
                let output = response
                    .get("output")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let finish = response_finish_reason(response).unwrap_or(Value::Null);
                parse_response_actions(output, self.format_error_template(), Some(&finish))
            }
        }
    }

    pub(super) fn assistant_message(&self, response: &Json) -> Json {
        if self.style == Style::Response {
            response.clone()
        } else {
            response
                .pointer("/choices/0/message")
                .cloned()
                .unwrap_or_else(|| json!({}))
        }
    }
}
