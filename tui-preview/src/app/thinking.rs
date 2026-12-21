use mini_swe_agent::Map;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thinking {
    High,
    Medium,
    Low,
    Minimal,
    None,
    ModelDefault,
}

impl Thinking {
    pub const ALL: [Self; 6] = [
        Self::ModelDefault,
        Self::High,
        Self::Medium,
        Self::Low,
        Self::Minimal,
        Self::None,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
            Self::Minimal => "minimal",
            Self::None => "none",
            Self::ModelDefault => "default",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        if value.eq_ignore_ascii_case("default") {
            return Some(Self::ModelDefault);
        }
        Self::ALL
            .into_iter()
            .find(|level| level.label().eq_ignore_ascii_case(value))
    }

    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|level| *level == self)
            .unwrap_or(0)
    }

    fn budget_tokens(self) -> u64 {
        match self {
            Self::High => 4096,
            Self::Medium => 2048,
            Self::Low | Self::Minimal => 1024,
            Self::None | Self::ModelDefault => 0,
        }
    }
}

impl Default for Thinking {
    fn default() -> Self {
        Self::ModelDefault
    }
}

pub fn apply(config: &mut Map, thinking: Thinking) -> Result<(), String> {
    if thinking == Thinking::ModelDefault {
        return Ok(());
    }
    let api_format = config
        .get("api_format")
        .and_then(Value::as_str)
        .unwrap_or("openai")
        .to_owned();
    let response = config
        .get("model_class")
        .and_then(Value::as_str)
        .is_some_and(|class| class.contains("response"));
    let kwargs = config.entry("model_kwargs").or_insert_with(|| json!({}));
    if !kwargs.is_object() {
        *kwargs = json!({});
    }
    let kwargs = kwargs.as_object_mut().expect("model_kwargs object");
    kwargs.remove("reasoning_effort");
    kwargs.remove("reasoning");
    kwargs.remove("thinking");
    if thinking == Thinking::None {
        return Ok(());
    }
    if api_format == "anthropic" {
        let max_tokens = kwargs
            .get("max_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(8192);
        if max_tokens <= 1024 {
            return Err(format!(
                "Anthropic thinking requires max_tokens greater than 1024 (got {max_tokens})"
            ));
        }
        let budget = thinking.budget_tokens().clamp(1024, max_tokens - 1);
        kwargs.insert(
            "thinking".into(),
            json!({"type": "enabled", "budget_tokens": budget}),
        );
    } else if response {
        kwargs.insert("reasoning".into(), json!({"effort": thinking.label()}));
    } else {
        kwargs.insert("reasoning_effort".into(), json!(thinking.label()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_provider_specific_thinking_payloads() {
        let mut openai = Map::new();
        apply(&mut openai, Thinking::High).unwrap();
        assert_eq!(
            openai
                .get("model_kwargs")
                .and_then(|kwargs| kwargs.get("reasoning_effort")),
            Some(&json!("high"))
        );

        let mut responses = Map::from_iter([(
            "model_class".into(),
            json!("minisweagent.models.litellm_response_model.LitellmResponseModel"),
        )]);
        apply(&mut responses, Thinking::Low).unwrap();
        assert_eq!(
            responses
                .get("model_kwargs")
                .and_then(|kwargs| kwargs.get("reasoning"))
                .and_then(|reasoning| reasoning.get("effort")),
            Some(&json!("low"))
        );

        let mut anthropic = Map::from_iter([("api_format".into(), json!("anthropic"))]);
        apply(&mut anthropic, Thinking::Medium).unwrap();
        assert_eq!(
            anthropic
                .get("model_kwargs")
                .and_then(|kwargs| kwargs.get("thinking"))
                .and_then(|thinking| thinking.get("budget_tokens")),
            Some(&json!(2048))
        );

        apply(&mut anthropic, Thinking::None).unwrap();
        assert!(
            anthropic
                .get("model_kwargs")
                .and_then(|kwargs| kwargs.get("thinking"))
                .is_none()
        );
    }

    #[test]
    fn default_is_selectable_and_preserves_model_config() {
        for level in Thinking::ALL {
            assert_eq!(Thinking::parse(level.label()), Some(level));
            assert_eq!(Thinking::ALL[level.index()], level);
        }
        let mut config =
            Map::from_iter([("model_kwargs".into(), json!({"reasoning_effort": "high"}))]);
        let original = config.clone();
        apply(&mut config, Thinking::ModelDefault).unwrap();
        assert_eq!(config, original);
    }

    #[test]
    fn anthropic_budgets_respect_provider_bounds() {
        let mut minimal = Map::from_iter([("api_format".into(), json!("anthropic"))]);
        apply(&mut minimal, Thinking::Minimal).unwrap();
        assert_eq!(
            minimal["model_kwargs"]["thinking"]["budget_tokens"],
            json!(1024)
        );

        let mut narrow = Map::from_iter([
            ("api_format".into(), json!("anthropic")),
            ("model_kwargs".into(), json!({"max_tokens": 1025})),
        ]);
        apply(&mut narrow, Thinking::High).unwrap();
        assert_eq!(
            narrow["model_kwargs"]["thinking"]["budget_tokens"],
            json!(1024)
        );

        let mut invalid = Map::from_iter([
            ("api_format".into(), json!("anthropic")),
            ("model_kwargs".into(), json!({"max_tokens": 1024})),
        ]);
        assert!(apply(&mut invalid, Thinking::Low).is_err());
    }
}
