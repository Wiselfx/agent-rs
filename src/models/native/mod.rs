use crate::{
    Json, Map, Result,
    config::with_defaults,
    control::CancellationToken,
    environments::CommandOutput,
    error::value_error,
    models::{
        Model,
        actions::{
            expand_multimodal, format_observation_messages, format_toolcall_observation_messages,
            format_toolcall_observation_messages_impl, timestamp,
        },
        registry::{self, model_info_with_custom},
        serialized_model, stats,
    },
};
use serde_json::{Value, json};
use std::{env, time::Duration};

mod anthropic;
mod cost;
mod query;
mod transport;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    LiteLLM,
    OpenRouter,
    Portkey,
    Requesty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Toolcall,
    Textbased,
    Response,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    OpenAi,
    Anthropic,
}

pub struct NativeModel {
    pub provider: Provider,
    pub style: Style,
    pub config: Map,
    pub type_name: String,
    client: reqwest::blocking::Client,
    custom_registry: Json,
    session_id: String,
    cancellation: Option<CancellationToken>,
}

fn default_observation() -> &'static str {
    "{% if output.exception_info %}<exception>{{output.exception_info}}</exception>\n{% endif %}<returncode>{{output.returncode}}</returncode>\n<output>\n{{output.output}}</output>"
}

fn public_config(config: &Map) -> Map {
    let mut config = config.clone();
    config.remove("api_key");
    if let Some(kwargs) = config
        .get_mut("model_kwargs")
        .and_then(Value::as_object_mut)
    {
        kwargs.remove("api_key");
    }
    config
}

pub fn model_defaults(provider: Provider, style: Style, model_name: &str) -> Json {
    let cost_tracking = env::var("MSWEA_COST_TRACKING").unwrap_or_else(|_| "default".into());
    let mut config = serde_json::Map::new();
    config.insert("model_name".into(), json!(model_name));
    config.insert("model_kwargs".into(), json!({}));
    config.insert("set_cache_control".into(), Value::Null);
    config.insert("cost_tracking".into(), json!(cost_tracking));
    config.insert("format_error_template".into(), json!("{{ error }}"));
    config.insert("observation_template".into(), json!(default_observation()));
    config.insert("multimodal_regex".into(), json!(""));
    if provider == Provider::LiteLLM || provider == Provider::Portkey {
        config.insert(
            "litellm_model_registry".into(),
            env::var("LITELLM_MODEL_REGISTRY_PATH")
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
    }
    if provider == Provider::LiteLLM {
        config.insert("context_window".into(), Value::Null);
        config.insert("pricing".into(), Value::Null);
    }
    if provider == Provider::Portkey {
        config.insert("provider".into(), json!(""));
        config.insert("litellm_model_name_override".into(), json!(""));
    }
    if style == Style::Textbased {
        config.insert(
            "action_regex".into(),
            json!(r"```mswea_bash_command\s*\n(.*?)\n```"),
        );
        config.insert("format_error_template".into(), json!("Please always provide EXACTLY ONE action in triple backticks, found {{actions|length}} actions."));
    }
    Value::Object(config)
}

impl NativeModel {
    pub fn new(
        provider: Provider,
        style: Style,
        mut config: Map,
        type_name: impl Into<String>,
    ) -> Result<Self> {
        let model_name = config
            .get("model_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        config = with_defaults(config, model_defaults(provider, style, &model_name));
        let custom_registry = config
            .get("litellm_model_registry")
            .and_then(Value::as_str)
            .filter(|p| std::path::Path::new(p).is_file())
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str::<Json>(&text).ok())
            .unwrap_or_else(|| json!({}));
        let timeout_secs = config
            .get("model_kwargs")
            .and_then(Value::as_object)
            .and_then(|kwargs| kwargs.get("timeout"))
            .and_then(Value::as_u64)
            .filter(|seconds| *seconds > 0)
            .unwrap_or(60);
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .build()?;
        let session_id = config
            .get("session_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        if provider == Provider::Portkey && env::var("PORTKEY_API_KEY").is_err() {
            return Err(value_error(
                "Portkey API key is required. Set PORTKEY_API_KEY in ~/.config/mini-swe-agent/.env.",
            ));
        }
        Ok(Self {
            provider,
            style,
            config,
            type_name: type_name.into(),
            client,
            custom_registry,
            session_id,
            cancellation: None,
        })
    }

    pub fn type_name_for(provider: Provider, style: Style) -> &'static str {
        match (provider, style) {
            (Provider::LiteLLM, Style::Toolcall) => {
                "minisweagent.models.litellm_model.LitellmModel"
            }
            (Provider::LiteLLM, Style::Textbased) => {
                "minisweagent.models.litellm_textbased_model.LitellmTextbasedModel"
            }
            (Provider::LiteLLM, Style::Response) => {
                "minisweagent.models.litellm_response_model.LitellmResponseModel"
            }
            (Provider::OpenRouter, Style::Toolcall) => {
                "minisweagent.models.openrouter_model.OpenRouterModel"
            }
            (Provider::OpenRouter, Style::Textbased) => {
                "minisweagent.models.openrouter_textbased_model.OpenRouterTextbasedModel"
            }
            (Provider::OpenRouter, Style::Response) => {
                "minisweagent.models.openrouter_response_model.OpenRouterResponseModel"
            }
            (Provider::Portkey, Style::Toolcall) => {
                "minisweagent.models.portkey_model.PortkeyModel"
            }
            (Provider::Portkey, Style::Response) => {
                "minisweagent.models.portkey_response_model.PortkeyResponseAPIModel"
            }
            (Provider::Requesty, Style::Toolcall) => {
                "minisweagent.models.requesty_model.RequestyModel"
            }
            _ => "minisweagent.models.litellm_model.LitellmModel",
        }
    }

    fn model_name(&self) -> &str {
        self.config
            .get("model_name")
            .and_then(Value::as_str)
            .unwrap_or("")
    }
    fn info(&self) -> Option<&Map> {
        model_info_with_custom(self.model_name(), Some(&self.custom_registry))
    }
    fn cost_info(&self) -> Option<&Map> {
        self.config
            .get("litellm_model_name_override")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .and_then(|name| model_info_with_custom(name, Some(&self.custom_registry)))
            .or_else(|| self.info())
    }
    fn cache_mode(&self) -> Option<&str> {
        self.config.get("set_cache_control").and_then(Value::as_str)
    }
    fn observation_template(&self) -> &str {
        self.config
            .get("observation_template")
            .and_then(Value::as_str)
            .unwrap_or(default_observation())
    }
    fn format_error_template(&self) -> &str {
        self.config
            .get("format_error_template")
            .and_then(Value::as_str)
            .unwrap_or("{{ error }}")
    }
    fn multimodal_regex(&self) -> &str {
        self.config
            .get("multimodal_regex")
            .and_then(Value::as_str)
            .unwrap_or("")
    }

    fn payload_kwargs(&self) -> Map {
        self.config
            .get("model_kwargs")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }
}

impl Model for NativeModel {
    fn query(&mut self, messages: &[Json]) -> Result<Json> {
        let response = self.query_with_retry(messages, false)?;
        let cost = self.calculate_cost(&response)?;
        stats::add(cost)?;
        let usage = registry::usage(&response);
        match self.parse_actions(&response) {
            Ok(actions) => {
                let mut message = self.assistant_message(&response);
                let mut extra = Map::new();
                extra.insert("actions".into(), json!(actions));
                if self.style != Style::Response {
                    extra.insert("response".into(), response.clone());
                }
                if self.provider == Provider::LiteLLM {
                    extra.insert("usage".into(), json!(usage));
                }
                extra.insert("cost".into(), json!(cost));
                extra.insert("timestamp".into(), json!(timestamp()));
                if let Some(object) = message.as_object_mut() {
                    object.insert("extra".into(), Value::Object(extra));
                }
                Ok(message)
            }
            Err(mut error) => {
                let mut extras = Map::from_iter([
                    ("cost".into(), json!(cost)),
                    ("response".into(), response.clone()),
                ]);
                if self.provider == Provider::LiteLLM {
                    extras.insert("usage".into(), json!(usage));
                }
                if let Some(first) = error.messages.first_mut().and_then(Value::as_object_mut) {
                    let old = first
                        .remove("extra")
                        .and_then(|v| v.as_object().cloned())
                        .unwrap_or_default();
                    old.into_iter().for_each(|(k, v)| {
                        extras.insert(k, v);
                    });
                    first.insert("extra".into(), Value::Object(extras));
                }
                Err(error)
            }
        }
    }

    fn query_text(&mut self, messages: &[Json]) -> Result<Json> {
        let response = self.query_with_retry(messages, true)?;
        let cost = self.calculate_cost(&response)?;
        stats::add(cost)?;
        let usage = registry::usage(&response);
        let content = if self.style == Style::Response {
            response
                .get("output")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter(|item| item.get("type").and_then(Value::as_str) == Some("message"))
                        .flat_map(|item| {
                            item.get("content")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default()
                        })
                        .filter(|part| {
                            part.get("type").and_then(Value::as_str) == Some("output_text")
                        })
                        .filter_map(|part| {
                            part.get("text").and_then(Value::as_str).map(str::to_owned)
                        })
                        .collect::<String>()
                })
                .unwrap_or_default()
        } else {
            match response.pointer("/choices/0/message/content") {
                Some(Value::String(text)) => text.clone(),
                Some(Value::Array(parts)) => parts
                    .iter()
                    .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|part| part.get("text").and_then(Value::as_str))
                    .collect(),
                _ => String::new(),
            }
        };
        let mut extra = Map::from_iter([
            ("response".into(), response),
            ("cost".into(), json!(cost)),
            ("timestamp".into(), json!(timestamp())),
        ]);
        if self.provider == Provider::LiteLLM {
            extra.insert("usage".into(), json!(usage));
        }
        Ok(json!({
            "role": "assistant",
            "content": content,
            "extra": Value::Object(extra)
        }))
    }

    fn format_message(&self, message: Json) -> Json {
        if self.style == Style::Response {
            let mut object = message.as_object().cloned().unwrap_or_default();
            object.insert("type".into(), json!("message"));
            object
                .entry("role".to_owned())
                .or_insert_with(|| json!("user"));
            if let Some(Value::String(text)) = object.get("content").cloned() {
                object.insert("content".into(), json!([{"type":"input_text","text":text}]));
            }
            if object.get("extra").is_none_or(|v| v.is_null()) {
                object.remove("extra");
            }
            Value::Object(object)
        } else {
            expand_multimodal(message.clone(), self.multimodal_regex()).unwrap_or(message)
        }
    }

    fn format_observation_messages(
        &self,
        message: &Json,
        outputs: &[CommandOutput],
        template_vars: &Map,
    ) -> Result<Vec<Json>> {
        match self.style {
            Style::Textbased => format_observation_messages(
                outputs,
                self.observation_template(),
                template_vars,
                self.multimodal_regex(),
            ),
            Style::Toolcall => {
                let actions = message
                    .get("extra")
                    .and_then(|e| e.get("actions"))
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                format_toolcall_observation_messages(
                    actions,
                    outputs,
                    self.observation_template(),
                    template_vars,
                    self.multimodal_regex(),
                )
            }
            Style::Response => {
                let actions = message
                    .get("extra")
                    .and_then(|e| e.get("actions"))
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                format_toolcall_observation_messages_impl(
                    actions,
                    outputs,
                    self.observation_template(),
                    template_vars,
                    "",
                    true,
                )
            }
        }
    }

    fn get_template_vars(&self) -> Map {
        public_config(&self.config)
    }
    fn serialize(&self) -> Json {
        serialized_model(&self.type_name, &public_config(&self.config))
    }
    fn get_context_window(&self) -> Option<u64> {
        self.config
            .get("context_window")
            .and_then(Value::as_u64)
            .filter(|v| *v > 0)
            .or_else(|| {
                self.info()
                    .and_then(|i| i.get("max_input_tokens"))
                    .and_then(Value::as_u64)
                    .filter(|v| *v > 0)
            })
    }
    fn config(&self) -> &Map {
        &self.config
    }
    fn config_mut(&mut self) -> &mut Map {
        &mut self.config
    }
    fn set_cancellation_token(&mut self, token: CancellationToken) {
        self.cancellation = Some(token);
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn native_model(model_name: &str, session_id: Option<&str>) -> NativeModel {
        let mut config = Map::new();
        config.insert("model_name".into(), json!(model_name));
        if let Some(session_id) = session_id {
            config.insert("session_id".into(), json!(session_id));
        }
        NativeModel::new(Provider::LiteLLM, Style::Toolcall, config, "test").unwrap()
    }

    #[test]
    fn opencode_go_uses_go_route_and_session_header() {
        let model = native_model("opencode_go/deepseek-v4.1-flash", None);
        let (url, transport, api_model) = model.endpoint().unwrap();
        assert_eq!(transport, Transport::OpenAi);
        assert_eq!(api_model, "deepseek-v4.1-flash");
        assert!(url.ends_with("/chat/completions"));
        assert!(!model.session_id.is_empty());

        let request = model.request_builder(&url, &json!({})).build().unwrap();
        assert_eq!(
            request
                .headers()
                .get("x-opencode-session")
                .unwrap()
                .to_str()
                .unwrap(),
            model.session_id
        );
    }

    #[test]
    fn opencode_go_honors_configured_session_id() {
        let model = native_model("opencode-go/deepseek-v4.1-flash", Some("session-123"));
        let request = model
            .request_builder("https://example.test/chat/completions", &json!({}))
            .build()
            .unwrap();
        assert_eq!(
            request
                .headers()
                .get("x-opencode-session")
                .unwrap()
                .to_str()
                .unwrap(),
            "session-123"
        );
    }

    #[test]
    fn other_models_do_not_get_opencode_session_header() {
        let model = native_model("openai/example-model", None);
        let request = model
            .request_builder("https://example.test/chat/completions", &json!({}))
            .build()
            .unwrap();
        assert!(!request.headers().contains_key("x-opencode-session"));
    }
}
