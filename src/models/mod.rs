pub mod actions;
mod deterministic;
pub mod discovery;
mod native;
mod registry;
pub mod stats;

pub use crate::content::get_content_string;
pub use actions::{
    bash_tool as BASH_TOOL, bash_tool_response as BASH_TOOL_RESPONSE_API,
    expand_multimodal_content, format_observation_messages, format_toolcall_observation_messages,
    parse_regex_actions, parse_toolcall_actions, parse_toolcall_actions_response, prepare_messages,
    set_cache_control,
};
pub use deterministic::{DeterministicModel, DeterministicStyle};
pub use discovery::{
    ApiFormat, AuthStyle, DiscoveredModel, LoginKind, LoginRequest, fetch_models, parse_models,
};
pub use native::{NativeModel, Provider, Style};

use crate::{
    Json, Map, Result, control::CancellationToken, environments::CommandOutput, error::value_error,
};
use serde_json::Value;
use std::{any::Any, env};

pub trait Model: Send {
    fn query(&mut self, messages: &[Json]) -> Result<Json>;
    fn query_text(&mut self, messages: &[Json]) -> Result<Json>;
    fn format_message(&self, message: Json) -> Json;
    fn format_observation_messages(
        &self,
        message: &Json,
        outputs: &[CommandOutput],
        template_vars: &Map,
    ) -> Result<Vec<Json>>;
    fn get_template_vars(&self) -> Map;
    fn serialize(&self) -> Json;
    fn get_context_window(&self) -> Option<u64> {
        None
    }
    fn config(&self) -> &Map;
    fn config_mut(&mut self) -> &mut Map;
    fn set_cancellation_token(&mut self, _token: CancellationToken) {}
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

pub fn serialized_model(type_name: &str, config: &Map) -> Json {
    serde_json::json!({"info":{"config":{"model":config,"model_type":type_name}}})
}

pub fn get_model_name(input: Option<&str>, config: &Map) -> Result<String> {
    if let Some(name) = input.filter(|s| !s.is_empty()) {
        return Ok(name.to_owned());
    }
    if let Some(name) = config
        .get("model_name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return Ok(name.to_owned());
    }
    if let Ok(name) = env::var("MSWEA_MODEL_NAME") {
        if !name.is_empty() {
            return Ok(name);
        }
    }
    Err(value_error("No default model set."))
}

pub fn get_model(config: Map) -> Result<Box<dyn Model>> {
    get_model_with_name(None, &config)
}

pub fn get_model_with_name(input: Option<&str>, config: &Map) -> Result<Box<dyn Model>> {
    let mut config = config.clone();
    let name = get_model_name(input, &config)?;
    config.insert("model_name".into(), Json::String(name.clone()));
    let spec = config
        .remove("model_class")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    // Upstream `_MODEL_CLASS_MAPPING`: bare shortcuts plus the exact built-in
    // full paths. Custom dotted import paths are a documented gap.
    let (provider, style) = match spec.as_str() {
        "" | "litellm" | "minisweagent.models.litellm_model.LitellmModel" => {
            (Provider::LiteLLM, Style::Toolcall)
        }
        "litellm_textbased"
        | "minisweagent.models.litellm_textbased_model.LitellmTextbasedModel" => {
            (Provider::LiteLLM, Style::Textbased)
        }
        "litellm_response" | "minisweagent.models.litellm_response_model.LitellmResponseModel" => {
            (Provider::LiteLLM, Style::Response)
        }
        "openrouter" | "minisweagent.models.openrouter_model.OpenRouterModel" => {
            (Provider::OpenRouter, Style::Toolcall)
        }
        "openrouter_textbased"
        | "minisweagent.models.openrouter_textbased_model.OpenRouterTextbasedModel" => {
            (Provider::OpenRouter, Style::Textbased)
        }
        "openrouter_response"
        | "minisweagent.models.openrouter_response_model.OpenRouterResponseModel" => {
            (Provider::OpenRouter, Style::Response)
        }
        "portkey" | "minisweagent.models.portkey_model.PortkeyModel" => {
            (Provider::Portkey, Style::Toolcall)
        }
        "portkey_response"
        | "minisweagent.models.portkey_response_model.PortkeyResponseAPIModel" => {
            (Provider::Portkey, Style::Response)
        }
        "requesty" | "minisweagent.models.requesty_model.RequestyModel" => {
            (Provider::Requesty, Style::Toolcall)
        }
        "deterministic" | "minisweagent.models.test_models.DeterministicModel" => {
            return Ok(Box::new(DeterministicModel::new(
                DeterministicStyle::Text,
                config,
            )));
        }
        "minisweagent.models.test_models.DeterministicToolcallModel" => {
            return Ok(Box::new(DeterministicModel::new(
                DeterministicStyle::Toolcall,
                config,
            )));
        }
        "minisweagent.models.test_models.DeterministicResponseAPIToolcallModel" => {
            return Ok(Box::new(DeterministicModel::new(
                DeterministicStyle::Response,
                config,
            )));
        }
        _ => {
            return Err(value_error(format!(
                "Unknown model class: {spec} (available: litellm, litellm_textbased, litellm_response, openrouter, openrouter_textbased, openrouter_response, portkey, portkey_response, requesty, deterministic)"
            )));
        }
    };
    let type_name = NativeModel::type_name_for(provider, style);
    if provider == Provider::LiteLLM
        && name.to_lowercase().contains("anthropic")
        && !config.contains_key("set_cache_control")
    {
        config.insert(
            "set_cache_control".into(),
            Json::String("default_end".into()),
        );
    }
    Ok(Box::new(NativeModel::new(
        provider, style, config, type_name,
    )?))
}
