use crate::{
    Json, Map, Result, VERSION,
    agents::compaction,
    config::{recursive_merge, with_defaults},
    content::{message_extra, message_role},
    control::{CancellationToken, cancellation_error},
    environments::Environment,
    error::{ErrorKind, MiniError},
    models::Model,
    template::render,
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, time::Instant};

pub const DEFAULT_TYPE: &str = "minisweagent.agents.default.DefaultAgent";

pub fn agent_defaults() -> Json {
    let mut defaults = serde_json::Map::new();
    // system_template and instance_template are required (no defaults), as upstream.
    defaults.insert("step_limit".into(), json!(0));
    defaults.insert("cost_limit".into(), json!(3.0));
    defaults.insert("wall_time_limit_seconds".into(), json!(0));
    defaults.insert("max_consecutive_format_errors".into(), json!(3));
    defaults.insert("output_path".into(), Value::Null);
    defaults.insert("context".into(), json!({}));
    Value::Object(defaults)
}

#[derive(Clone, Copy)]
pub struct AgentStats {
    pub step: u64,
    pub cost: f64,
    pub context_tokens: u64,
    pub context_window: u64,
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    pub cache_write_tokens: u64,
}

#[derive(Default)]
struct UsageTotals {
    context: u64,
    prompt: u64,
    cached: u64,
    written: u64,
}

pub struct DefaultAgent {
    pub model: Box<dyn Model>,
    pub env: Box<dyn Environment>,
    pub config: Map,
    pub messages: Vec<Json>,
    pub extra_template_vars: Map,
    pub cost: f64,
    pub n_calls: u64,
    pub n_consecutive_format_errors: u64,
    pub context_start: usize,
    pub n_compactions: u64,
    pub n_truncations: u64,
    start_time: Instant,
    observer: Option<Box<dyn FnMut(&[Json], AgentStats) + Send>>,
    cancellation: Option<CancellationToken>,
    query_hook: Option<Box<dyn FnMut() -> Result<Option<Json>> + Send>>,
    action_hook: Option<Box<dyn FnMut(&[Json]) -> Result<()> + Send>>,
    submit_hook: Option<Box<dyn FnMut() -> Result<()> + Send>>,
}

fn context_class(config: &Map) -> &str {
    let class = config
        .get("context")
        .and_then(|context| context.get("context_class"))
        .and_then(Value::as_str)
        .unwrap_or("compact");
    match class {
        "minisweagent.context.full.FullContext" => "full",
        "minisweagent.context.truncate.TruncateContext" => "truncate",
        "minisweagent.context.compact.CompactContext" => "compact",
        other => other,
    }
}

fn validate_context_class(config: &Map) -> Result<()> {
    let class = context_class(config);
    // Upstream `_CONTEXT_MAPPING` shortcuts plus the exact built-in full paths;
    // custom dotted import paths are a documented gap.
    if matches!(
        class,
        "full"
            | "truncate"
            | "compact"
            | "minisweagent.context.full.FullContext"
            | "minisweagent.context.truncate.TruncateContext"
            | "minisweagent.context.compact.CompactContext"
    ) {
        Ok(())
    } else {
        Err(crate::error::value_error(format!(
            "Unknown context type: {class}"
        )))
    }
}

/// Upstream config fields are typed (pydantic); reject wrong types at
/// construction instead of silently defaulting.
fn integer_field(config: &Map, key: &str) -> Result<i64> {
    let value = config.get(key).unwrap_or(&Value::Null);
    match value.as_i64() {
        Some(value) => Ok(value),
        None => match value.as_f64() {
            // pydantic coerces 3.0 to int, but rejects 3.5 or non-numbers
            Some(value) if value.fract() == 0.0 => Ok(value as i64),
            _ => Err(MiniError::typed(
                "ValueError",
                format!("{key} must be an integer, got {value}"),
            )),
        },
    }
}

fn float_field(config: &Map, key: &str) -> Result<f64> {
    let value = config.get(key).unwrap_or(&Value::Null);
    match value.as_f64() {
        Some(value) => Ok(value),
        None => Err(MiniError::typed(
            "ValueError",
            format!("{key} must be a number, got {value}"),
        )),
    }
}

fn validate_config(config: &mut Map) -> Result<()> {
    for key in ["system_template", "instance_template"] {
        match config.get(key) {
            Some(Value::String(_)) => {}
            other => {
                return Err(MiniError::typed(
                    "ValueError",
                    format!(
                        "{key} is required and must be a string, got {}",
                        other.unwrap_or(&Value::Null)
                    ),
                ));
            }
        }
    }
    for key in [
        "step_limit",
        "wall_time_limit_seconds",
        "max_consecutive_format_errors",
    ] {
        let value = integer_field(config, key)?;
        config.insert(key.into(), json!(value));
    }
    let cost_limit = float_field(config, "cost_limit")?;
    config.insert("cost_limit".into(), json!(cost_limit));
    if let Some(context) = config.get("context").and_then(Value::as_object) {
        for key in ["threshold", "keep_ratio"] {
            if let Some(value) = context.get(key) {
                if value.as_f64().is_none() {
                    return Err(MiniError::typed(
                        "ValueError",
                        format!("context.{key} must be a number, got {value}"),
                    ));
                }
            }
        }
    }
    Ok(())
}

impl DefaultAgent {
    pub fn new(model: Box<dyn Model>, env: Box<dyn Environment>, mut config: Map) -> Result<Self> {
        config = with_defaults(config, agent_defaults());
        validate_context_class(&config)?;
        validate_config(&mut config)?;
        Ok(Self {
            model,
            env,
            config,
            messages: Vec::new(),
            extra_template_vars: Map::new(),
            cost: 0.0,
            n_calls: 0,
            n_consecutive_format_errors: 0,
            context_start: compaction::N_PRESERVED_MESSAGES,
            n_compactions: 0,
            n_truncations: 0,
            start_time: Instant::now(),
            observer: None,
            cancellation: None,
            query_hook: None,
            action_hook: None,
            submit_hook: None,
        })
    }

    pub fn type_name(&self) -> &'static str {
        DEFAULT_TYPE
    }
    pub fn output_path(&self) -> Option<PathBuf> {
        self.config
            .get("output_path")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    }
    pub fn set_output_path(&mut self, path: Option<PathBuf>) {
        self.config.insert(
            "output_path".into(),
            path.map(|p| json!(p.to_string_lossy()))
                .unwrap_or(Value::Null),
        );
    }
    pub fn step_limit(&self) -> u64 {
        self.config
            .get("step_limit")
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }
    pub fn cost_limit(&self) -> f64 {
        self.config
            .get("cost_limit")
            .and_then(Value::as_f64)
            .unwrap_or(3.0)
    }
    fn limits_exceeded(&self) -> bool {
        (self.step_limit() > 0 && self.step_limit() <= self.n_calls)
            || (self.cost_limit() > 0.0 && self.cost_limit() <= self.cost)
    }

    pub fn get_template_vars(&self) -> Map {
        recursive_merge([
            Value::Object(self.config.clone()), Value::Object(self.env.get_template_vars()), Value::Object(self.model.get_template_vars()),
            json!({"n_model_calls":self.n_calls,"model_cost":self.cost,"elapsed_seconds":self.start_time.elapsed().as_secs()}),
            Value::Object(self.extra_template_vars.clone()),
        ]).as_object().cloned().unwrap_or_default()
    }

    pub fn render_template(&self, template: &str) -> Result<String> {
        render(template, &self.get_template_vars())
    }

    pub fn set_message_observer(
        &mut self,
        observer: impl FnMut(&[Json], AgentStats) + Send + 'static,
    ) {
        self.observer = Some(Box::new(observer));
    }

    pub fn set_cancellation_token(&mut self, token: CancellationToken) {
        self.model.set_cancellation_token(token.clone());
        self.env.set_cancellation_token(token.clone());
        self.cancellation = Some(token);
    }

    pub fn set_query_hook(&mut self, hook: impl FnMut() -> Result<Option<Json>> + Send + 'static) {
        self.query_hook = Some(Box::new(hook));
    }

    pub fn set_action_hook(&mut self, hook: impl FnMut(&[Json]) -> Result<()> + Send + 'static) {
        self.action_hook = Some(Box::new(hook));
    }

    pub fn set_submit_hook(&mut self, hook: impl FnMut() -> Result<()> + Send + 'static) {
        self.submit_hook = Some(Box::new(hook));
    }

    fn cancelled(&self) -> bool {
        self.cancellation
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
    }

    fn usage_totals(&self) -> UsageTotals {
        let mut totals = UsageTotals::default();
        for usage in self
            .messages
            .iter()
            .filter_map(|message| message.pointer("/extra/usage"))
        {
            let get = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
            totals.prompt += get("prompt_tokens");
            totals.cached += get("cached_tokens");
            totals.written += get("cache_write_tokens");
            if get("prompt_tokens") > 0 {
                totals.context = get("prompt_tokens") + get("completion_tokens");
            }
        }
        totals
    }

    pub fn add_messages(&mut self, messages: Vec<Json>) -> Vec<Json> {
        self.messages.extend(messages.iter().cloned());
        let usage = self.usage_totals();
        let stats = AgentStats {
            step: self.n_calls,
            cost: self.cost,
            context_tokens: usage.context,
            context_window: self.model.get_context_window().unwrap_or(0),
            prompt_tokens: usage.prompt,
            cached_tokens: usage.cached,
            cache_write_tokens: usage.written,
        };
        if let Some(observer) = self.observer.as_mut() {
            observer(&messages, stats);
        }
        messages
    }

    pub fn run(&mut self, task: String, extra: Map) -> Result<Json> {
        self.extra_template_vars.insert("task".into(), json!(task));
        self.extra_template_vars.extend(extra);
        self.messages = Vec::new();
        let system = self.model.format_message(json!({"role":"system","content":self.render_template(self.config.get("system_template").and_then(Value::as_str).unwrap_or(""))?}));
        let instance = self.model.format_message(json!({"role":"user","content":self.render_template(self.config.get("instance_template").and_then(Value::as_str).unwrap_or(""))?}));
        self.add_messages(vec![system, instance]);
        loop {
            let result = self.step();
            match result {
                Ok(_) => self.n_consecutive_format_errors = 0,
                Err(error) if error.kind == ErrorKind::Format => {
                    self.cost += error
                        .messages
                        .first()
                        .and_then(|m| m.pointer("/extra/cost"))
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    let mut messages = error.messages;
                    self.n_consecutive_format_errors += 1;
                    let limit = self
                        .config
                        .get("max_consecutive_format_errors")
                        .and_then(Value::as_i64)
                        .unwrap_or(3);
                    if limit > 0 && (limit as u64) <= self.n_consecutive_format_errors {
                        messages.push(json!({"role":"exit","content":"RepeatedFormatError","extra":{"exit_status":"RepeatedFormatError","submission":""}}));
                    }
                    self.add_messages(messages);
                }
                Err(error) if error.kind == ErrorKind::Submitted => {
                    if let Some(hook) = self.submit_hook.as_mut() {
                        match hook() {
                            Ok(()) => self.add_messages(error.messages),
                            Err(interrupt) if interrupt.kind == ErrorKind::Interrupt => {
                                self.add_messages(interrupt.messages)
                            }
                            Err(interrupt) => return Err(interrupt),
                        };
                    } else {
                        self.add_messages(error.messages);
                    }
                }
                Err(error)
                    if matches!(
                        error.kind,
                        ErrorKind::Limits | ErrorKind::Time | ErrorKind::Interrupt
                    ) =>
                {
                    self.add_messages(error.messages);
                }
                Err(error) => {
                    let text = error.to_string();
                    let name = error.type_name();
                    self.add_messages(vec![self.model.format_message(json!({"role":"exit","content":text,"extra":{"exit_status":name,"submission":"","exception_str":text,"traceback":text}}))]);
                    self.save(self.output_path(), Vec::new())?;
                    return Err(error);
                }
            }
            self.save(self.output_path(), Vec::new())?;
            if self
                .messages
                .last()
                .is_some_and(|m| message_role(m) == "exit")
            {
                break;
            }
        }
        Ok(Value::Object(message_extra(
            self.messages.last().unwrap_or(&json!({})),
        )))
    }

    pub fn step(&mut self) -> Result<Vec<Json>> {
        self.query()
            .and_then(|message| self.execute_actions(&message))
    }

    pub fn query(&mut self) -> Result<Json> {
        if self.cancelled() {
            return Err(cancellation_error());
        }
        if let Some(hook) = self.query_hook.as_mut() {
            if let Some(message) = hook()? {
                self.add_messages(vec![message.clone()]);
                return Ok(message);
            }
        }
        if self.limits_exceeded() {
            return Err(MiniError::exit("LimitsExceeded"));
        }
        let wall = self
            .config
            .get("wall_time_limit_seconds")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if wall > 0 && wall <= self.start_time.elapsed().as_secs() {
            return Err(MiniError::exit("TimeExceeded"));
        }
        self.n_calls += 1;
        let messages = self.context_messages()?;
        let message = self.model.query(&messages)?;
        if self.cancelled() {
            return Err(cancellation_error());
        }
        self.cost += message
            .pointer("/extra/cost")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        self.add_messages(vec![message.clone()]);
        Ok(message)
    }

    fn selected_messages(&self) -> Vec<Json> {
        let mut messages: Vec<Json> = self.messages.iter().take(2).cloned().collect();
        if self.context_start < self.messages.len() {
            messages.extend(self.messages[self.context_start..].iter().cloned());
        }
        messages
    }

    fn context_messages(&mut self) -> Result<Vec<Json>> {
        let class = context_class(&self.config).to_owned();
        if class == "full" {
            return Ok(self.messages.clone());
        }
        if !matches!(class.as_str(), "compact" | "truncate") {
            return Err(crate::error::value_error(format!(
                "Unknown context type: {class}"
            )));
        }
        let window = self
            .model
            .get_context_window()
            .ok_or_else(|| crate::error::value_error("Please set `model.context_window`."))?;
        let messages = self.selected_messages();
        let threshold = self
            .config
            .get("context")
            .and_then(|context| context.get("threshold"))
            .and_then(Value::as_f64)
            .unwrap_or(0.9);
        let Some(tokens) = compaction::context_tokens(&messages) else {
            return Ok(messages);
        };
        if (tokens as f64) < threshold * window as f64 {
            return Ok(messages);
        }
        if class == "truncate" {
            let keep_ratio = self
                .config
                .get("context")
                .and_then(|context| context.get("keep_ratio"))
                .and_then(Value::as_f64)
                .unwrap_or(0.5);
            let start = compaction::find_truncation_start(
                &self.messages,
                self.context_start,
                (keep_ratio * window as f64) as usize,
            );
            if let Some(start) = start {
                self.context_start = start;
                self.n_truncations += 1;
                return Ok(self.selected_messages());
            }
            return Ok(messages);
        }

        let prompt_template = self
            .config
            .get("context")
            .and_then(|context| context.get("prompt_template"))
            .and_then(Value::as_str)
            .unwrap_or(compaction::DEFAULT_PROMPT_TEMPLATE)
            .to_owned();
        let request = self.model.format_message(json!({
            "role": "user",
            "content": self.render_template(&prompt_template)?
        }));
        let mut query_messages = messages.clone();
        query_messages.push(request.clone());
        let response = self.model.query_text(&query_messages)?;
        self.n_calls += 1;
        self.cost += response
            .pointer("/extra/cost")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let summary = response
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if summary.is_empty() {
            return Ok(messages);
        }
        let summary_template = self
            .config
            .get("context")
            .and_then(|context| context.get("summary_template"))
            .and_then(Value::as_str)
            .unwrap_or(compaction::DEFAULT_SUMMARY_TEMPLATE)
            .to_owned();
        let mut vars = self.get_template_vars();
        vars.insert("summary".into(), json!(summary));
        let content = render(&summary_template, &vars)?;
        let summary_message = self.model.format_message(json!({
            "role": "user",
            "content": content,
            "extra": {"compaction": {
                "replaced_messages": [self.context_start, self.messages.len()],
                "request": request,
                "response": response
            }}
        }));
        self.add_messages(vec![summary_message]);
        self.context_start = self.messages.len() - 1;
        self.n_compactions += 1;
        Ok(self.selected_messages())
    }

    pub fn execute_actions(&mut self, message: &Json) -> Result<Vec<Json>> {
        let actions = message
            .pointer("/extra/actions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if self.cancelled() {
            return Err(cancellation_error());
        }
        let hook_error = match self.action_hook.as_mut() {
            Some(hook) => hook(&actions).err(),
            None => None,
        };
        if let Some(error) = hook_error {
            // Tool-call providers require an observation even when execution is rejected.
            let observations =
                self.model
                    .format_observation_messages(message, &[], &self.get_template_vars())?;
            self.add_messages(observations);
            return Err(error);
        }
        let mut outputs = Vec::new();
        for action in &actions {
            if self.cancelled() {
                return Err(cancellation_error());
            }
            match self.env.execute(action, "", None) {
                Ok(output) => outputs.push(output),
                Err(error) => {
                    if self.action_hook.is_some() || self.submit_hook.is_some() {
                        let observations = self.model.format_observation_messages(
                            message,
                            &outputs,
                            &self.get_template_vars(),
                        )?;
                        self.add_messages(observations);
                    }
                    return Err(error);
                }
            }
        }
        if self.cancelled() {
            return Err(cancellation_error());
        }
        let vars = self.get_template_vars();
        let observations = self
            .model
            .format_observation_messages(message, &outputs, &vars)?;
        Ok(self.add_messages(observations))
    }

    pub fn serialize(&self) -> Json {
        let empty = json!({});
        let last = self.messages.last().unwrap_or(&empty);
        let mut data = json!({
            "info": {
                "model_stats": {"instance_cost":self.cost,"api_calls":self.n_calls},
                "config": {"agent":self.config,"agent_type":self.type_name()},
                "mini_version":VERSION,
                "exit_status":last.pointer("/extra/exit_status").cloned().unwrap_or_else(||json!("")),
                "submission":last.pointer("/extra/submission").cloned().unwrap_or_else(||json!(""))
            },
            "messages":self.messages,
            "trajectory_format":"mini-swe-agent-1.1"
        });
        let class = context_class(&self.config);
        match class {
            "compact" => {
                data["info"]["context"] =
                    json!({"start":self.context_start,"n_compactions":self.n_compactions});
            }
            "truncate" => {
                data["info"]["context"] =
                    json!({"start":self.context_start,"n_truncations":self.n_truncations});
            }
            _ => {}
        }
        recursive_merge([data, self.model.serialize(), self.env.serialize()])
    }

    pub fn save(&self, path: Option<PathBuf>, extra: Vec<Json>) -> Result<Json> {
        let mut data = self.serialize();
        for value in extra {
            data = recursive_merge([data, value]);
        }
        if let Some(path) = path {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&path, serde_json::to_string_pretty(&data)?)?;
        }
        Ok(data)
    }
}

pub fn get_agent(
    model: Box<dyn Model>,
    env: Box<dyn Environment>,
    mut config: Map,
    default_type: &str,
) -> Result<DefaultAgent> {
    let spec = config
        .remove("agent_class")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| default_type.to_owned());
    // Upstream `_AGENT_MAPPING` shortcuts plus the full built-in path; custom
    // dotted import paths are a documented gap.
    match spec.as_str() {
        "default" | "minisweagent.agents.default.DefaultAgent" => {
            DefaultAgent::new(model, env, config)
        }
        _ => Err(crate::error::value_error(format!(
            "Unknown agent type: {spec} (available: default)"
        ))),
    }
}
