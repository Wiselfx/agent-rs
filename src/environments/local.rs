use super::{
    Environment,
    output::{CommandOutput, check_finished},
    run_command_with_cancel, serialized_environment, string_map, system_template_vars,
    timeout_value,
};
use crate::{
    Json, Map, Result,
    config::with_defaults,
    control::{CancellationToken, cancellation_error},
};
use serde_json::json;
use std::{collections::HashMap, env, path::PathBuf};

pub const TYPE_NAME: &str = "minisweagent.environments.local.LocalEnvironment";

pub struct LocalEnvironment {
    pub config: Map,
    cancellation: Option<CancellationToken>,
}

impl LocalEnvironment {
    pub fn new(config: Map) -> Self {
        Self {
            config: with_defaults(config, json!({"cwd": "", "env": {}, "timeout": 30})),
            cancellation: None,
        }
    }
}

impl Environment for LocalEnvironment {
    fn execute(&mut self, action: &Json, cwd: &str, timeout: Option<u64>) -> Result<CommandOutput> {
        let command = super::action_command(action);
        let current_dir;
        let workdir = if cwd.is_empty() {
            self.config.get("cwd").and_then(Json::as_str).unwrap_or("")
        } else {
            cwd
        };
        let workdir = if workdir.is_empty() {
            current_dir = env::current_dir()?.to_string_lossy().into_owned();
            current_dir.as_str()
        } else {
            workdir
        };
        let mut vars: HashMap<String, String> = env::vars().collect();
        vars.extend(string_map(&self.config, "env"));
        #[cfg(unix)]
        let output = run_command_with_cancel(
            "/bin/sh",
            &["-c".into(), command.into()],
            PathBuf::from(workdir).as_path(),
            &vars,
            timeout_value(&self.config, timeout),
            self.cancellation.as_ref(),
            true,
        );
        #[cfg(windows)]
        let output = run_command_with_cancel(
            &env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()),
            &["/C".into(), command.into()],
            PathBuf::from(workdir).as_path(),
            &vars,
            timeout_value(&self.config, timeout),
            self.cancellation.as_ref(),
            false,
        );
        if self
            .cancellation
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
        {
            return Err(cancellation_error());
        }
        check_finished(&output)?;
        Ok(output)
    }
    fn get_template_vars(&self) -> Map {
        let mut vars = self.config.clone();
        vars.extend(system_template_vars());
        vars.extend(env::vars().map(|(k, v)| (k, json!(v))).collect::<Map>());
        vars
    }
    fn serialize(&self) -> Json {
        serialized_environment(TYPE_NAME, &self.config)
    }
    fn type_name(&self) -> &str {
        TYPE_NAME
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
}

pub fn _type_check(_: Option<Json>) -> Option<Json> {
    None
}
