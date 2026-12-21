use crate::{Json, Map, Result};
use serde_json::{Value, json};

pub(super) fn anthropic_request(
    model: &str,
    messages: &[Json],
    _tool: Json,
    kwargs: &Map,
) -> Result<Json> {
    let mut system = Vec::new();
    let mut converted = Vec::new();
    for message in messages {
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("user");
        if role == "system" {
            if let Some(text) = message.get("content").and_then(Value::as_str) {
                system.push(json!({"type":"text","text":text}));
            }
            continue;
        }
        if role == "tool" {
            let block = json!({"type":"tool_result","tool_use_id":message.get("tool_call_id"),"content":message.get("content").cloned().unwrap_or_else(||json!("")),"cache_control":message.get("cache_control")});
            if converted
                .last()
                .and_then(|m: &Json| m.get("role"))
                .and_then(Value::as_str)
                == Some("user")
            {
                converted
                    .last_mut()
                    .unwrap()
                    .get_mut("content")
                    .unwrap()
                    .as_array_mut()
                    .unwrap()
                    .push(block);
            } else {
                converted.push(json!({"role":"user","content":[block]}));
            }
            continue;
        }
        let mut blocks = Vec::new();
        match message.get("content") {
            Some(Value::String(text)) => blocks.push(json!({"type":"text","text":text})),
            Some(Value::Array(items)) => {
                for item in items {
                    match item.get("type").and_then(Value::as_str) {
                        Some("text") => blocks.push(item.clone()),
                        Some("image_url") => {
                            let url = item
                                .pointer("/image_url/url")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if url.starts_with("data:") {
                                let (header, data) =
                                    url.split_once(',').unwrap_or(("data:image/png;base64", ""));
                                let media = header
                                    .strip_prefix("data:")
                                    .and_then(|s| s.split(';').next())
                                    .unwrap_or("image/png");
                                blocks.push(json!({"type":"image","source":{"type":"base64","media_type":media,"data":data}}));
                            } else {
                                blocks.push(
                                    json!({"type":"image","source":{"type":"url","url":url}}),
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        if role == "assistant" {
            if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    let function = call.get("function").unwrap_or(&Value::Null);
                    let input = serde_json::from_str(
                        function
                            .get("arguments")
                            .and_then(Value::as_str)
                            .unwrap_or("{}"),
                    )
                    .unwrap_or_else(|_| json!({}));
                    blocks.push(json!({"type":"tool_use","id":call.get("id"),"name":function.get("name"),"input":input}));
                }
            }
        }
        converted.push(json!({"role":role,"content":blocks}));
    }
    let mut body = Map::from_iter([
        ("model".into(), json!(model)),
        ("messages".into(), json!(converted)),
        (
            "max_tokens".into(),
            json!(
                kwargs
                    .get("max_tokens")
                    .cloned()
                    .unwrap_or_else(|| json!(8192))
            ),
        ),
        (
            "tools".into(),
            json!([{"name":"bash","description":"Execute a bash command","input_schema":{"type":"object","properties":{"command":{"type":"string","description":"The bash command to execute"}},"required":["command"]}}]),
        ),
    ]);
    if !system.is_empty() {
        body.insert("system".into(), json!(system));
    }
    for (key, value) in kwargs {
        if !matches!(key.as_str(), "drop_params" | "api_base" | "model") {
            body.insert(key.clone(), value.clone());
        }
    }
    Ok(Value::Object(body))
}

pub(super) fn anthropic_response_to_openai(response: Json) -> Json {
    let mut content = Vec::new();
    let mut calls = Vec::new();
    let mut reasoning = String::new();
    if let Some(blocks) = response.get("content").and_then(Value::as_array) {
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => content.push(json!({"type":"text","text":block.get("text")})),
                Some("thinking") => reasoning.push_str(block.get("thinking").and_then(Value::as_str).unwrap_or("")),
                Some("tool_use") => calls.push(json!({"id":block.get("id"),"type":"function","function":{"name":block.get("name"),"arguments":block.get("input").unwrap_or(&json!({})).to_string()}})),
                _ => {}
            }
        }
    }
    let input = response
        .pointer("/usage/input_tokens")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let output = response
        .pointer("/usage/output_tokens")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let mut message = Map::from_iter([
        ("role".into(), json!("assistant")),
        ("content".into(), json!(content)),
    ]);
    if !reasoning.is_empty() {
        message.insert("reasoning_content".into(), json!(reasoning));
    }
    if !calls.is_empty() {
        message.insert("tool_calls".into(), json!(calls));
    }
    json!({"choices":[{"message":Value::Object(message),"finish_reason":if calls.is_empty(){"stop"}else{"tool_calls"}}],"usage":{"prompt_tokens":input,"completion_tokens":output,"total_tokens":input+output,"cache_read_input_tokens":response.pointer("/usage/cache_read_input_tokens").cloned().unwrap_or_else(||json!(0)),"cache_creation_input_tokens":response.pointer("/usage/cache_creation_input_tokens").cloned().unwrap_or_else(||json!(0))}})
}
