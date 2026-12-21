#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Confirm,
    Yolo,
    Human,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Confirm => "confirm",
            Self::Yolo => "yolo",
            Self::Human => "human",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "confirm" => Some(Self::Confirm),
            "yolo" => Some(Self::Yolo),
            "human" => Some(Self::Human),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct RunOptions {
    pub mode: Mode,
    pub mode_explicit: bool,
    pub task: Option<String>,
    pub config_specs: Vec<String>,
    pub model_name: Option<String>,
    pub model_class: Option<String>,
    pub agent_class: Option<String>,
    pub environment_class: Option<String>,
    pub cost_limit: Option<f64>,
    pub output: Option<String>,
    pub exit_immediately: bool,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            mode: Mode::Confirm,
            mode_explicit: false,
            task: None,
            config_specs: Vec::new(),
            model_name: None,
            model_class: None,
            agent_class: None,
            environment_class: None,
            cost_limit: None,
            output: None,
            exit_immediately: false,
        }
    }
}

pub enum ParseOutcome {
    Run(RunOptions),
    Help(&'static str),
}

pub const HELP: &str = "Run the mini-swe-agent TUI.\n\n\
Options:\n\
  -h, --help                 Show this help\n\
  -t, --task <task>          Run an initial task\n\
  -c, --config <spec>        Config file or key=value override; repeatable\n\
  -m, --model <name>         Model name\n\
      --model-class <class>  Model class\n\
      --agent-class <class>  Agent class (default or interactive)\n\
      --environment-class <class>\n\
      --confirm              Ask before executing LM commands (default)\n\
  -y, --yolo                 Execute LM commands without confirmation\n\
  -u, --human                Start in human-command mode\n\
  -l, --cost-limit <usd>     Cost limit; 0 disables it\n\
  -o, --output <path>        Trajectory output path\n\
      --exit-immediately     Do not prompt before accepting submission\n\n\
In-TUI commands: /c confirm, /y yolo, /u human, /v detail, /thinking, /login, /logout, /help, /exit";

pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<ParseOutcome, String> {
    let mut options = RunOptions::default();
    let mut iter = args.into_iter();
    while let Some(argument) = iter.next() {
        let (flag, attached) = argument
            .split_once('=')
            .map(|(flag, value)| (flag, Some(value)))
            .unwrap_or((argument.as_str(), None));
        match flag {
            "-h" | "--help" => return Ok(ParseOutcome::Help(HELP)),
            "-y" | "--yolo" => set_mode(&mut options, Mode::Yolo),
            "-u" | "--human" => set_mode(&mut options, Mode::Human),
            "--confirm" => set_mode(&mut options, Mode::Confirm),
            "--exit-immediately" => options.exit_immediately = true,
            "-t" | "--task" => options.task = Some(value(flag, attached, &mut iter)?),
            "-c" | "--config" => options.config_specs.push(value(flag, attached, &mut iter)?),
            "-m" | "--model" => options.model_name = Some(value(flag, attached, &mut iter)?),
            "--model-class" => options.model_class = Some(value(flag, attached, &mut iter)?),
            "--agent-class" => options.agent_class = Some(value(flag, attached, &mut iter)?),
            "--environment-class" => {
                options.environment_class = Some(value(flag, attached, &mut iter)?)
            }
            "-l" | "--cost-limit" => {
                let raw = value(flag, attached, &mut iter)?;
                let parsed = raw
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite() && *value >= 0.0)
                    .ok_or_else(|| format!("Invalid cost limit: {raw}"))?;
                options.cost_limit = Some(parsed);
            }
            "-o" | "--output" => options.output = Some(value(flag, attached, &mut iter)?),
            _ => return Err(format!("Unknown argument: {argument}\n\n{HELP}")),
        }
    }
    Ok(ParseOutcome::Run(options))
}

fn set_mode(options: &mut RunOptions, mode: Mode) {
    options.mode = mode;
    options.mode_explicit = true;
}

fn value(
    flag: &str,
    attached: Option<&str>,
    iter: &mut impl Iterator<Item = String>,
) -> Result<String, String> {
    let value = match attached {
        Some(value) => value.to_owned(),
        None => iter
            .next()
            .ok_or_else(|| format!("Missing value for {flag}"))?,
    };
    if value.is_empty() {
        Err(format!("Missing value for {flag}"))
    } else {
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_confirm_mode() {
        let ParseOutcome::Run(options) = parse_args(std::iter::empty()).unwrap() else {
            panic!("expected run options");
        };
        assert_eq!(options.mode, Mode::Confirm);
        assert!(!options.mode_explicit);
    }

    #[test]
    fn parses_upstream_flags_and_human_mode() {
        let ParseOutcome::Run(options) = parse_args(
            [
                "-y",
                "-t",
                "fix it",
                "-c",
                "mini.yaml",
                "-c",
                "model.model_kwargs.temperature=0",
                "-m",
                "demo",
                "-l",
                "0",
                "-u",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap() else {
            panic!("expected run options");
        };
        assert_eq!(options.mode, Mode::Human);
        assert_eq!(options.task.as_deref(), Some("fix it"));
        assert_eq!(options.config_specs.len(), 2);
        assert_eq!(options.model_name.as_deref(), Some("demo"));
        assert_eq!(options.cost_limit, Some(0.0));
    }
}
