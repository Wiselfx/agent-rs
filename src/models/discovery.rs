use crate::{
    Json, Map, Result,
    error::value_error,
    models::{NativeModel, Provider, Style, registry::model_info},
};
use serde_json::{Value, json};
use std::time::Duration;
use url::Url;

const OPENCODE_GO_MODELS_URL: &str = "https://opencode.ai/inference/go/v1/models";
const OPENCODE_GO_OPENAI_BASE: &str = "https://opencode.ai/inference/go/openai/v1";
const OPENCODE_GO_ANTHROPIC_BASE: &str = "https://opencode.ai/inference/go/anthropic/v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginKind {
    OpenCodeGo,
    OpenAi,
    Anthropic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiFormat {
    OpenAi,
    Anthropic,
}

impl ApiFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthStyle {
    Bearer,
    Anthropic,
}

impl AuthStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bearer => "bearer",
            Self::Anthropic => "anthropic",
        }
    }
}

#[derive(Clone)]
pub struct LoginRequest {
    pub kind: LoginKind,
    pub base_url: Option<String>,
    pub api_key: String,
}

#[derive(Clone, Debug)]
pub struct DiscoveredModel {
    pub id: String,
    pub name: String,
    pub context_window: Option<u64>,
    pub output_limit: Option<u64>,
    pub capabilities: Vec<String>,
    pub modalities: Vec<String>,
    pub style: Style,
    pub api_format: ApiFormat,
    pub auth_style: AuthStyle,
    pub base_url: String,
    pub model_name: String,
    pub api_model: String,
    pub pricing: Option<Map>,
}

impl DiscoveredModel {
    pub fn config(&self, api_key: &str) -> Map {
        let mut config = Map::from_iter([
            ("model_name".into(), json!(self.model_name)),
            ("api_model".into(), json!(self.api_model)),
            (
                "model_class".into(),
                json!(NativeModel::type_name_for(Provider::LiteLLM, self.style)),
            ),
            ("base_url".into(), json!(self.base_url)),
            ("api_format".into(), json!(self.api_format.as_str())),
            ("auth_style".into(), json!(self.auth_style.as_str())),
            ("api_key".into(), json!(api_key)),
            ("cost_tracking".into(), json!("ignore_errors")),
            ("litellm_model_name_override".into(), json!(self.api_model)),
        ]);
        if let Some(context_window) = self.context_window {
            config.insert("context_window".into(), json!(context_window));
        }
        if let Some(output_limit) = self.output_limit {
            config.insert("max_output_tokens".into(), json!(output_limit));
        }
        if let Some(pricing) = &self.pricing {
            config.insert("pricing".into(), Value::Object(pricing.clone()));
        }
        config
    }
}

pub fn fetch_models(request: &LoginRequest) -> Result<Vec<DiscoveredModel>> {
    validate_key(&request.api_key, request.kind == LoginKind::OpenCodeGo)?;
    let (url, default_base) = match request.kind {
        LoginKind::OpenCodeGo => (
            OPENCODE_GO_MODELS_URL.to_owned(),
            OPENCODE_GO_OPENAI_BASE.to_owned(),
        ),
        LoginKind::OpenAi | LoginKind::Anthropic => {
            let base = request
                .base_url
                .as_deref()
                .ok_or_else(|| value_error("A custom base URL is required."))?;
            let base = normalize_base_url(base)?;
            (format!("{base}/models"), base)
        }
    };
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut builder = client.get(&url);
    match request.kind {
        LoginKind::OpenCodeGo | LoginKind::OpenAi => {
            if !request.api_key.is_empty() {
                builder = builder.bearer_auth(&request.api_key);
            }
        }
        LoginKind::Anthropic => {
            if !request.api_key.is_empty() {
                builder = builder.header("x-api-key", &request.api_key);
            }
            builder = builder.header("anthropic-version", "2023-06-01");
        }
    }
    let response = builder.send()?;
    let status = response.status();
    let body = response.text()?;
    if !status.is_success() {
        return Err(value_error(format!(
            "Model list failed with HTTP {status}: {}",
            body.chars().take(300).collect::<String>()
        )));
    }
    let payload: Json = serde_json::from_str(&body)?;
    parse_models(&payload, request.kind, &default_base)
}

pub fn parse_models(
    payload: &Json,
    kind: LoginKind,
    default_base: &str,
) -> Result<Vec<DiscoveredModel>> {
    let items = payload
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| value_error("Model list response is missing data[]."))?;
    let mut models = Vec::new();
    for item in items {
        if item
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind != "chat")
        {
            continue;
        }
        if let Some(model) = parse_model(item, kind, default_base)? {
            models.push(model);
        }
    }
    models.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    if models.is_empty() {
        return Err(value_error("The endpoint returned no usable chat models."));
    }
    Ok(models)
}

fn validate_key(key: &str, required: bool) -> Result<()> {
    if required && key.trim().is_empty() {
        return Err(value_error("An OpenCode API key is required."));
    }
    if key.contains(['\r', '\n']) {
        return Err(value_error("API keys cannot contain newlines."));
    }
    Ok(())
}

fn normalize_base_url(input: &str) -> Result<String> {
    let mut url = Url::parse(input.trim())
        .map_err(|error| value_error(format!("Invalid provider URL: {error}")))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(value_error(
            "Provider URL must be an HTTP(S) URL without embedded credentials, query, or fragment.",
        ));
    }
    let mut path = url.path().trim_end_matches('/').to_owned();
    for suffix in ["/chat/completions", "/responses", "/messages", "/models"] {
        if path.ends_with(suffix) {
            path.truncate(path.len() - suffix.len());
            break;
        }
    }
    url.set_path(path.trim_end_matches('/'));
    Ok(url.to_string().trim_end_matches('/').to_owned())
}

fn parse_model(
    item: &Json,
    kind: LoginKind,
    default_base: &str,
) -> Result<Option<DiscoveredModel>> {
    let Some(id) = item
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    else {
        return Ok(None);
    };
    let registry = model_info(id);
    let Some((style, api_format, auth_style, base_url)) =
        api_choice(item, kind, id, default_base, registry)?
    else {
        return Ok(None);
    };
    let base_url = normalize_base_url(&base_url)?;
    let name = item
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(id)
        .to_owned();
    let context_window = item
        .pointer("/limit/context")
        .and_then(Value::as_u64)
        .or_else(|| item.get("contextWindow").and_then(Value::as_u64))
        .or_else(|| {
            registry
                .and_then(|info| info.get("max_input_tokens"))
                .and_then(Value::as_u64)
        });
    let output_limit = item
        .pointer("/limit/output")
        .and_then(Value::as_u64)
        .or_else(|| item.get("maxTokens").and_then(Value::as_u64))
        .or_else(|| {
            registry
                .and_then(|info| info.get("max_output_tokens"))
                .and_then(Value::as_u64)
        });
    let model_name = match kind {
        LoginKind::OpenCodeGo => format!("opencode-go/{id}"),
        LoginKind::OpenAi | LoginKind::Anthropic => id.to_owned(),
    };
    Ok(Some(DiscoveredModel {
        id: id.to_owned(),
        name,
        context_window,
        output_limit,
        capabilities: capabilities(item, registry),
        modalities: modalities(item, registry),
        style,
        api_format,
        auth_style,
        base_url,
        model_name,
        api_model: id.to_owned(),
        pricing: pricing(item),
    }))
}

fn api_choice(
    item: &Json,
    kind: LoginKind,
    id: &str,
    default_base: &str,
    registry: Option<&Map>,
) -> Result<Option<(Style, ApiFormat, AuthStyle, String)>> {
    let api = item.get("api").and_then(Value::as_object);
    let entry = |key: &str| api.and_then(|api| api.get(key));
    let base = |entry: Option<&Json>, fallback: &str| {
        entry
            .and_then(|entry| entry.get("base_url"))
            .and_then(Value::as_str)
            .unwrap_or(fallback)
            .to_owned()
    };
    match kind {
        LoginKind::OpenCodeGo => {
            if let Some(entry) = entry("chat-completions") {
                return Ok(Some((
                    Style::Toolcall,
                    ApiFormat::OpenAi,
                    AuthStyle::Bearer,
                    base(Some(entry), OPENCODE_GO_OPENAI_BASE),
                )));
            }
            if let Some(entry) = entry("messages") {
                return Ok(Some((
                    Style::Toolcall,
                    ApiFormat::Anthropic,
                    AuthStyle::Bearer,
                    base(Some(entry), OPENCODE_GO_ANTHROPIC_BASE),
                )));
            }
            if let Some(entry) = entry("responses") {
                return Ok(Some((
                    Style::Response,
                    ApiFormat::OpenAi,
                    AuthStyle::Bearer,
                    base(Some(entry), OPENCODE_GO_OPENAI_BASE),
                )));
            }
            if api.is_some() {
                return Ok(None);
            }
            let anthropic = id.starts_with("claude")
                || registry
                    .and_then(|info| info.get("litellm_provider"))
                    .and_then(Value::as_str)
                    == Some("anthropic");
            Ok(Some(if anthropic {
                (
                    Style::Toolcall,
                    ApiFormat::Anthropic,
                    AuthStyle::Bearer,
                    OPENCODE_GO_ANTHROPIC_BASE.to_owned(),
                )
            } else {
                (
                    Style::Toolcall,
                    ApiFormat::OpenAi,
                    AuthStyle::Bearer,
                    OPENCODE_GO_OPENAI_BASE.to_owned(),
                )
            }))
        }
        LoginKind::OpenAi => {
            if let Some(entry) = entry("responses") {
                return Ok(Some((
                    Style::Response,
                    ApiFormat::OpenAi,
                    AuthStyle::Bearer,
                    base(Some(entry), default_base),
                )));
            }
            let entry = entry("chat-completions");
            Ok(Some((
                Style::Toolcall,
                ApiFormat::OpenAi,
                AuthStyle::Bearer,
                base(entry, default_base),
            )))
        }
        LoginKind::Anthropic => Ok(Some((
            Style::Toolcall,
            ApiFormat::Anthropic,
            AuthStyle::Anthropic,
            base(entry("messages"), default_base),
        ))),
    }
}

fn capabilities(item: &Json, registry: Option<&Map>) -> Vec<String> {
    let mut output = Vec::new();
    if let Some(supported) = item
        .pointer("/capabilities/tools/supported")
        .and_then(Value::as_bool)
    {
        output.push(if supported { "tools" } else { "no tools" }.into());
    }
    if let Some(reasoning) = item.get("capabilities").and_then(|c| c.get("reasoning")) {
        if reasoning
            .get("supported")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            let effort = reasoning
                .get("effort")
                .and_then(Value::as_array)
                .map(|levels| {
                    levels
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default();
            output.push(if effort.is_empty() {
                "reasoning".into()
            } else {
                format!("reasoning: {effort}")
            });
        }
    }
    if output.is_empty()
        && (item
            .get("reasoning")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || registry
                .and_then(|info| info.get("supports_reasoning"))
                .and_then(Value::as_bool)
                .unwrap_or(false))
    {
        output.push("reasoning".into());
    }
    if output.is_empty() {
        output.push("capabilities unknown".into());
    }
    output
}

fn modalities(item: &Json, registry: Option<&Map>) -> Vec<String> {
    let mut output = Vec::new();
    for (pointer, key, label) in [
        ("/modalities/input", "input", "in"),
        ("/modalities/output", "output", "out"),
    ] {
        if let Some(values) = item.pointer(pointer).and_then(Value::as_array) {
            let values = values
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(",");
            if !values.is_empty() {
                output.push(format!("{label}: {values}"));
            }
        } else if label == "in" {
            if let Some(values) = item.get(key).and_then(Value::as_array) {
                let values = values
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(",");
                if !values.is_empty() {
                    output.push(format!("{label}: {values}"));
                }
            }
        }
    }
    if output.is_empty()
        && registry
            .and_then(|info| info.get("supports_vision"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        output.push("in: text,image".into());
    }
    if output.is_empty() {
        output.push("modalities unknown".into());
    }
    output
}

fn pricing(item: &Json) -> Option<Map> {
    let input = item
        .pointer("/cost/text/input/price")
        .and_then(Value::as_f64)
        .or_else(|| item.pointer("/cost/input").and_then(Value::as_f64));
    let output = item
        .pointer("/cost/text/output/price")
        .and_then(Value::as_f64)
        .or_else(|| item.pointer("/cost/output").and_then(Value::as_f64));
    let cache_read = item
        .pointer("/cost/text/input/cache/read")
        .and_then(Value::as_f64)
        .or_else(|| item.pointer("/cost/cacheRead").and_then(Value::as_f64));
    let cache_write = item
        .pointer("/cost/text/input/cache/write")
        .and_then(Value::as_f64)
        .or_else(|| item.pointer("/cost/cacheWrite").and_then(Value::as_f64));
    if input.is_none() && output.is_none() && cache_read.is_none() && cache_write.is_none() {
        return None;
    }
    Some(Map::from_iter([
        ("input".into(), json!(input.unwrap_or(0.0))),
        ("output".into(), json!(output.unwrap_or(0.0))),
        ("cache_read".into(), json!(cache_read.unwrap_or(0.0))),
        ("cache_write".into(), json!(cache_write.unwrap_or(0.0))),
    ]))
}
