use super::{AgentEvent, interaction, thinking};
use crate::args::{Mode, RunOptions};
use mini_swe_agent::{
    Json, Map,
    agents::get_agent,
    config::{get_config_from_spec, recursive_merge},
    control::CancellationToken,
    environments::get_environment,
    models::get_model,
};
use serde_json::{Value, json};
use std::{
    env,
    sync::{Arc, Mutex, mpsc::Sender},
};

pub(super) struct Launch {
    pub options: RunOptions,
    pub mode: Arc<Mutex<Mode>>,
    pub cancellation: CancellationToken,
    pub thinking: thinking::Thinking,
}

pub(super) fn run_agent(
    task: &str,
    sender: &Sender<AgentEvent>,
    login: Option<Map>,
    launch: Launch,
) -> Result<Json, String> {
    let config = load_config(&launch.options.config_specs)?;
    let mut model_config = section(&config, "model");
    if let Some(overrides) = login {
        model_config.extend(overrides);
    }
    if let Some(model_name) = &launch.options.model_name {
        model_config.insert("model_name".into(), json!(model_name));
    }
    if let Some(model_class) = &launch.options.model_class {
        model_config.insert("model_class".into(), json!(model_class));
    }
    thinking::apply(&mut model_config, launch.thinking)?;
    let model = get_model(model_config).map_err(|error| error.to_string())?;
    let model_name = model
        .config()
        .get("model_name")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_owned();

    let mut environment_config = section(&config, "environment");
    if let Some(class) = &launch.options.environment_class {
        environment_config.insert("environment_class".into(), json!(class));
    }
    let environment =
        get_environment(environment_config, "local").map_err(|error| error.to_string())?;
    let mut agent_config = section(&config, "agent");
    if let Some(cost_limit) = launch.options.cost_limit {
        agent_config.insert("cost_limit".into(), json!(cost_limit));
    }
    if let Some(output) = &launch.options.output {
        agent_config.insert("output_path".into(), json!(output));
    }
    if launch.options.exit_immediately {
        agent_config.insert("confirm_exit".into(), json!(false));
    }
    let agent_class = launch
        .options
        .agent_class
        .clone()
        .or_else(|| {
            agent_config
                .get("agent_class")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "interactive".into());
    if !matches!(
        agent_class.as_str(),
        "default"
            | "interactive"
            | "minisweagent.agents.default.DefaultAgent"
            | "minisweagent.agents.interactive.InteractiveAgent"
    ) {
        return Err(format!(
            "Unsupported agent class for the TUI: {agent_class}"
        ));
    }
    if !launch.options.mode_explicit {
        if let Some(mode) = agent_config
            .get("mode")
            .and_then(Value::as_str)
            .and_then(Mode::parse)
        {
            *launch
                .mode
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = mode;
        }
    }
    let confirm_exit = agent_config
        .get("confirm_exit")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let whitelist = agent_config
        .get("whitelist_actions")
        .and_then(Value::as_array)
        .map(|patterns| {
            patterns
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    agent_config.insert("agent_class".into(), json!("default"));
    let mut agent = get_agent(model, environment, agent_config, "default")
        .map_err(|error| error.to_string())?;
    agent.set_cancellation_token(launch.cancellation.clone());
    interaction::install_hooks(
        &mut agent,
        sender.clone(),
        launch.mode.clone(),
        launch.cancellation,
        whitelist,
        confirm_exit,
    );
    let mode = *launch
        .mode
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _ = sender.send(AgentEvent::Ready {
        model: model_name,
        mode,
    });
    let observer_sender = sender.clone();
    agent.set_message_observer(move |messages, stats| {
        let _ = observer_sender.send(AgentEvent::Messages {
            messages: messages.to_vec(),
            stats,
        });
    });
    agent
        .run(task.to_owned(), Map::new())
        .map_err(|error| error.to_string())
}

fn load_config(specs: &[String]) -> Result<Json, String> {
    let specs = if specs.is_empty() {
        vec![env::var("MSWEA_MINI_CONFIG_PATH").unwrap_or_else(|_| "mini.yaml".into())]
    } else {
        specs.to_vec()
    };
    let configs = specs
        .iter()
        .map(|spec| get_config_from_spec(spec).map_err(|error| error.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(recursive_merge(configs))
}

fn section(config: &Json, key: &str) -> Map {
    config
        .get(key)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

pub(super) fn message_reasoning(message: &Json) -> Option<String> {
    if let Some(text) = message
        .get("reasoning_content")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
    {
        return Some(text.to_owned());
    }
    let blocks = message.get("content")?.as_array()?;
    let text = blocks
        .iter()
        .filter(|block| {
            matches!(
                block.get("type").and_then(Value::as_str),
                Some("thinking" | "redacted_thinking" | "reasoning")
            )
        })
        .filter_map(|block| {
            block
                .get("thinking")
                .or_else(|| block.get("text"))
                .or_else(|| block.get("reasoning_content"))
                .and_then(Value::as_str)
        })
        .collect::<Vec<_>>()
        .join("\n");
    (!text.is_empty()).then_some(text)
}

pub(super) fn redact_secret(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        text.to_owned()
    } else {
        text.replace(secret, "[redacted]")
    }
}
