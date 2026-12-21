use super::{NativeModel, Provider, Style, Transport};
use crate::{Json, Result, error::value_error};
use serde_json::Value;
use std::env;

impl NativeModel {
    pub(super) fn endpoint(&self) -> Result<(String, Transport, String)> {
        if let Some(base) = self.config.get("base_url").and_then(Value::as_str) {
            let transport = match self.config.get("api_format").and_then(Value::as_str) {
                Some("anthropic") => Transport::Anthropic,
                _ => Transport::OpenAi,
            };
            let path = match (transport, self.style) {
                (Transport::Anthropic, _) => "messages",
                (Transport::OpenAi, Style::Response) => "responses",
                (Transport::OpenAi, _) => "chat/completions",
            };
            let api_model = self
                .config
                .get("api_model")
                .and_then(Value::as_str)
                .unwrap_or_else(|| self.model_name())
                .to_owned();
            return Ok((
                format!("{}/{}", base.trim_end_matches('/'), path),
                transport,
                api_model,
            ));
        }
        let kwargs = self.config.get("model_kwargs").and_then(Value::as_object);
        if let Some(base) = kwargs
            .and_then(|m| m.get("api_base"))
            .and_then(Value::as_str)
        {
            return Ok((
                format!(
                    "{}/{}",
                    base.trim_end_matches('/'),
                    if self.style == Style::Response {
                        "responses"
                    } else {
                        "chat/completions"
                    }
                ),
                Transport::OpenAi,
                self.model_name().to_owned(),
            ));
        }
        match self.provider {
            Provider::OpenRouter => Ok((
                format!(
                    "https://openrouter.ai/api/v1/{}",
                    if self.style == Style::Response {
                        "responses"
                    } else {
                        "chat/completions"
                    }
                ),
                Transport::OpenAi,
                self.model_name()
                    .trim_start_matches("openrouter/")
                    .to_owned(),
            )),
            Provider::Requesty => Ok((
                "https://router.requesty.ai/v1/chat/completions".into(),
                Transport::OpenAi,
                self.model_name().to_owned(),
            )),
            Provider::Portkey => Ok((
                format!(
                    "{}/{}",
                    env::var("PORTKEY_BASE_URL")
                        .unwrap_or_else(|_| "https://api.portkey.ai/v1".into())
                        .trim_end_matches('/'),
                    if self.style == Style::Response {
                        "responses"
                    } else {
                        "chat/completions"
                    }
                ),
                Transport::OpenAi,
                self.model_name().to_owned(),
            )),
            Provider::LiteLLM => {
                let name = self.model_name();
                if let Some(model) = name.strip_prefix("anthropic/") {
                    let base = env::var("ANTHROPIC_BASE_URL")
                        .unwrap_or_else(|_| "https://api.anthropic.com/v1".into());
                    return Ok((
                        format!("{}/messages", base.trim_end_matches('/')),
                        Transport::Anthropic,
                        model.to_owned(),
                    ));
                }
                if let Some(model) = name.strip_prefix("openrouter/") {
                    return Ok((
                        format!(
                            "https://openrouter.ai/api/v1/{}",
                            if self.style == Style::Response {
                                "responses"
                            } else {
                                "chat/completions"
                            }
                        ),
                        Transport::OpenAi,
                        model.to_owned(),
                    ));
                }
                let (base, model) = if let Some(model) = name.strip_prefix("openai/") {
                    (
                        env::var("OPENAI_BASE_URL")
                            .or_else(|_| env::var("OPENAI_API_BASE"))
                            .unwrap_or_else(|_| "https://api.openai.com/v1".into()),
                        model.to_owned(),
                    )
                } else if let Some(model) = name
                    .strip_prefix("opencode_go/")
                    .or_else(|| name.strip_prefix("opencode-go/"))
                {
                    (
                        env::var("OPENCODE_GO_BASE_URL").unwrap_or_else(|_| {
                            "https://opencode.ai/inference/go/openai/v1".into()
                        }),
                        model.to_owned(),
                    )
                } else if let Some(model) = name.strip_prefix("gemini/") {
                    (
                        env::var("GEMINI_BASE_URL")
                            .or_else(|_| env::var("GEMINI_API_BASE"))
                            .unwrap_or_else(|_| {
                                "https://generativelanguage.googleapis.com/v1beta/openai".into()
                            }),
                        model.to_owned(),
                    )
                } else if let Some(model) = name.strip_prefix("groq/") {
                    (
                        env::var("GROQ_BASE_URL")
                            .unwrap_or_else(|_| "https://api.groq.com/openai/v1".into()),
                        model.to_owned(),
                    )
                } else if let Some(model) = name.strip_prefix("deepseek/") {
                    (
                        env::var("DEEPSEEK_BASE_URL")
                            .unwrap_or_else(|_| "https://api.deepseek.com/v1".into()),
                        model.to_owned(),
                    )
                } else if let Some(model) = name.strip_prefix("mistral/") {
                    (
                        env::var("MISTRAL_BASE_URL")
                            .unwrap_or_else(|_| "https://api.mistral.ai/v1".into()),
                        model.to_owned(),
                    )
                } else if let Some(model) = name.strip_prefix("xai/") {
                    (
                        env::var("XAI_BASE_URL").unwrap_or_else(|_| "https://api.x.ai/v1".into()),
                        model.to_owned(),
                    )
                } else if let Some(model) = name
                    .strip_prefix("together_ai/")
                    .or_else(|| name.strip_prefix("together/"))
                {
                    (
                        env::var("TOGETHER_BASE_URL")
                            .unwrap_or_else(|_| "https://api.together.xyz/v1".into()),
                        model.to_owned(),
                    )
                } else if let Some(model) = name.strip_prefix("fireworks_ai/") {
                    (
                        env::var("FIREWORKS_BASE_URL")
                            .unwrap_or_else(|_| "https://api.fireworks.ai/inference/v1".into()),
                        model.to_owned(),
                    )
                } else if let Ok(base) =
                    env::var("OPENAI_BASE_URL").or_else(|_| env::var("OPENAI_API_BASE"))
                {
                    (base, name.to_owned())
                } else {
                    return Err(value_error(format!(
                        "No native Rust API route for model '{name}'. Set model_kwargs.api_base or use an OpenAI-compatible MSWEA model name."
                    )));
                };
                Ok((
                    format!(
                        "{}/{}",
                        base.trim_end_matches('/'),
                        if self.style == Style::Response {
                            "responses"
                        } else {
                            "chat/completions"
                        }
                    ),
                    Transport::OpenAi,
                    model,
                ))
            }
        }
    }

    pub(super) fn request_builder(
        &self,
        url: &str,
        body: &Json,
    ) -> reqwest::blocking::RequestBuilder {
        let mut builder = self.client.post(url).json(body);
        let name = self.model_name().to_lowercase();
        let key_name = if self.provider == Provider::OpenRouter || name.starts_with("openrouter/") {
            "OPENROUTER_API_KEY"
        } else if self.provider == Provider::Requesty {
            "REQUESTY_API_KEY"
        } else if self.provider == Provider::Portkey {
            "PORTKEY_API_KEY"
        } else if name.starts_with("opencode_go/") || name.starts_with("opencode-go/") {
            "OPENCODE_API_KEY"
        } else if name.starts_with("anthropic/") {
            "ANTHROPIC_API_KEY"
        } else if name.starts_with("gemini/") {
            "GEMINI_API_KEY"
        } else if name.starts_with("groq/") {
            "GROQ_API_KEY"
        } else if name.starts_with("deepseek/") {
            "DEEPSEEK_API_KEY"
        } else if name.starts_with("mistral/") {
            "MISTRAL_API_KEY"
        } else if name.starts_with("xai/") {
            "XAI_API_KEY"
        } else if name.starts_with("together") {
            "TOGETHER_API_KEY"
        } else if name.starts_with("fireworks") {
            "FIREWORKS_API_KEY"
        } else {
            "OPENAI_API_KEY"
        };
        let config_key = self
            .config
            .get("api_key")
            .and_then(Value::as_str)
            .filter(|key| !key.is_empty())
            .map(str::to_owned);
        let key = config_key.or_else(|| env::var(key_name).ok());
        if let Some(key) = key {
            let bearer = match self.config.get("auth_style").and_then(Value::as_str) {
                Some("bearer") => true,
                Some("anthropic") => false,
                _ => !name.starts_with("anthropic/"),
            };
            if self.provider == Provider::Portkey {
                builder = builder.header("x-portkey-api-key", key);
            } else if bearer {
                builder = builder.bearer_auth(key);
            } else {
                builder = builder
                    .header("x-api-key", key)
                    .header("anthropic-version", "2023-06-01");
            }
        }
        if name.starts_with("opencode_go/") || name.starts_with("opencode-go/") {
            builder = builder.header("x-opencode-session", self.session_id.as_str());
        }
        if self.provider == Provider::Portkey {
            if let Ok(key) = env::var("PORTKEY_VIRTUAL_KEY") {
                builder = builder.header("x-portkey-virtual-key", key);
            } else if let Some(provider) = self
                .config
                .get("provider")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                builder = builder.header("x-portkey-provider", provider);
            }
        }
        if self.provider == Provider::Requesty {
            builder = builder
                .header(
                    "HTTP-Referer",
                    "https://github.com/SWE-agent/mini-swe-agent",
                )
                .header("X-Title", "mini-swe-agent");
        }
        builder
    }
}
