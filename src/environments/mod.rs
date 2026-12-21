mod local;
pub mod output;

pub use local::LocalEnvironment;
pub use output::{CommandOutput, check_finished};

use crate::{
    Json, Map, Result, control::CancellationToken, environments::output::kill_process_group,
    error::value_error,
};
use os_pipe::pipe;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env,
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub trait Environment: Send {
    fn execute(&mut self, action: &Json, cwd: &str, timeout: Option<u64>) -> Result<CommandOutput>;
    fn get_template_vars(&self) -> Map;
    fn serialize(&self) -> Json;
    fn type_name(&self) -> &str;
    fn config(&self) -> &Map;
    fn config_mut(&mut self) -> &mut Map;
    fn set_cancellation_token(&mut self, _token: CancellationToken) {}
    fn container_id(&self) -> Option<&str> {
        None
    }
    fn executable(&self) -> Option<&str> {
        None
    }
}

pub fn serialized_environment(type_name: &str, config: &Map) -> Json {
    json!({"info": {"config": {"environment": config, "environment_type": type_name}}})
}

pub fn system_template_vars() -> Map {
    json!({
        "system": match env::consts::OS { "macos" => "Darwin", "linux" => "Linux", "windows" => "Windows", other => other },
        "release": os_info_release(),
        "version": os_info_version(),
        "machine": env::consts::ARCH,
        "node": Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default(),
        "processor": env::consts::ARCH,
    }).as_object().cloned().unwrap_or_default()
}

fn os_info_release() -> String {
    #[cfg(target_os = "macos")]
    {
        Command::new("uname")
            .arg("-r")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().into())
            .unwrap_or_default()
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .unwrap_or_default()
            .trim()
            .to_owned()
    }
}

fn os_info_version() -> String {
    Command::new("uname")
        .arg("-v")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().into())
        .unwrap_or_default()
}

fn display_command(program: &str, args: &[OsString]) -> String {
    let mut parts = vec![program.to_owned()];
    for arg in args {
        parts.push(arg.to_string_lossy().into_owned());
    }
    parts.join(" ")
}

fn drain_output(mut reader: impl Read) -> (std::io::Result<()>, String) {
    let mut bytes = Vec::new();
    let result = reader.read_to_end(&mut bytes);
    (
        result.map(|_| ()),
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

fn receive_output(
    receiver: &mpsc::Receiver<(std::io::Result<()>, String)>,
) -> (String, Option<std::io::Error>) {
    match receiver.recv() {
        Ok((result, output)) => (output, result.err()),
        Err(_) => (
            String::new(),
            Some(std::io::Error::other("command output reader stopped")),
        ),
    }
}

pub fn run_command(
    program: &str,
    args: &[OsString],
    cwd: &Path,
    env_vars: &HashMap<String, String>,
    timeout: u64,
    process_group: bool,
) -> CommandOutput {
    run_command_with_cancel(program, args, cwd, env_vars, timeout, None, process_group)
}

pub fn run_command_with_cancel(
    program: &str,
    args: &[OsString],
    cwd: &Path,
    env_vars: &HashMap<String, String>,
    timeout: u64,
    cancellation: Option<&CancellationToken>,
    process_group: bool,
) -> CommandOutput {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .envs(env_vars)
        .stdin(Stdio::inherit());
    let (reader, writer) = match pipe() {
        Ok(pipes) => pipes,
        Err(error) => return CommandOutput::failure(String::new(), error, "OSError"),
    };
    command
        .stdout(Stdio::from(writer.try_clone().expect("pipe clone")))
        .stderr(Stdio::from(writer));
    #[cfg(unix)]
    if process_group {
        use std::os::unix::process::CommandExt;
        // Upstream uses `start_new_session=True` (setsid): the child leaves the
        // controlling terminal and leads a new session whose pgid is its pid,
        // so the whole group can still be killed on timeout.
        // SAFETY: `setsid` has no preconditions beyond being single-threaded at
        // spawn time, which holds directly after fork in `pre_exec`.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return CommandOutput::failure(String::new(), error, "OSError"),
    };
    let pid = child.id();
    drop(command);
    let (sender, receiver) = mpsc::channel();
    let reader_thread = thread::spawn(move || {
        let _ = sender.send(drain_output(reader));
    });
    let start = Instant::now();
    let mut status = None;
    let mut output = None;
    let mut reader_done = false;
    let mut read_error = None;
    loop {
        if status.is_none() {
            match child.try_wait() {
                Ok(found) => status = found,
                Err(error) => {
                    if process_group {
                        kill_process_group(pid);
                    } else {
                        let _ = child.kill();
                    }
                    let _ = child.wait();
                    if !reader_done {
                        let (bytes, _) = receive_output(&receiver);
                        output = Some(bytes);
                    }
                    let _ = reader_thread.join();
                    return CommandOutput::failure(output.unwrap_or_default(), error, "OSError");
                }
            }
        }
        if !reader_done {
            match receiver.try_recv() {
                Ok((result, bytes)) => {
                    output = Some(bytes);
                    read_error = result.err();
                    reader_done = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    output = Some(String::new());
                    read_error = Some(std::io::Error::other("command output reader stopped"));
                    reader_done = true;
                }
            }
        }
        if let Some(error) = read_error.take() {
            if process_group {
                kill_process_group(pid);
            } else {
                let _ = child.kill();
            }
            let _ = child.wait();
            let _ = reader_thread.join();
            return CommandOutput::failure(output.unwrap_or_default(), error, "OSError");
        }
        if status.is_some() && reader_done {
            break;
        }
        if cancellation.is_some_and(CancellationToken::is_cancelled) {
            if process_group {
                kill_process_group(pid);
            } else {
                let _ = child.kill();
            }
            let _ = child.wait();
            if !reader_done {
                let (bytes, _) = receive_output(&receiver);
                output = Some(bytes);
            }
            let _ = reader_thread.join();
            return CommandOutput::failure(
                output.unwrap_or_default(),
                "Interrupted by user",
                "UserInterruption",
            );
        }
        if start.elapsed() >= Duration::from_secs(timeout) {
            if process_group {
                kill_process_group(pid);
            } else {
                let _ = child.kill();
            }
            let _ = child.wait();
            if !reader_done {
                let (bytes, _) = receive_output(&receiver);
                output = Some(bytes);
            }
            let _ = reader_thread.join();
            return CommandOutput::failure(
                output.unwrap_or_default(),
                format!(
                    "Command '{}' timed out after {} seconds",
                    display_command(program, args),
                    timeout
                ),
                "TimeoutExpired",
            );
        }
        thread::sleep(Duration::from_millis(10));
    }
    let _ = reader_thread.join();
    CommandOutput::success(
        output.unwrap_or_default(),
        status_code(status.expect("child status")),
    )
}

#[cfg(unix)]
fn status_code(status: ExitStatus) -> i64 {
    use std::os::unix::process::ExitStatusExt;
    status
        .signal()
        .map(|s| -(s as i64))
        .or_else(|| status.code().map(i64::from))
        .unwrap_or(-1)
}
#[cfg(windows)]
fn status_code(status: ExitStatus) -> i64 {
    status.code().map(i64::from).unwrap_or(-1)
}

pub fn string_list(config: &Map, key: &str) -> Vec<OsString> {
    config
        .get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(OsString::from)
                .collect()
        })
        .unwrap_or_default()
}

pub fn string_map(config: &Map, key: &str) -> HashMap<String, String> {
    config
        .get(key)
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

pub fn timeout_value(config: &Map, override_timeout: Option<u64>) -> u64 {
    // Upstream: `timeout or self.config.timeout` -- an explicit 0 falls back.
    let requested = override_timeout.filter(|timeout| *timeout > 0);
    requested
        .or_else(|| config.get("timeout").and_then(Value::as_u64))
        .unwrap_or(30)
}

pub fn action_command(action: &Json) -> String {
    action
        .get("command")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub fn get_environment(mut config: Map, default_type: &str) -> Result<Box<dyn Environment>> {
    let spec = config
        .remove("environment_class")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| default_type.to_owned());
    // Upstream `_ENVIRONMENT_MAPPING` shortcut plus the full built-in path;
    // other environments and custom dotted import paths are a documented gap.
    match spec.as_str() {
        "local" | "minisweagent.environments.local.LocalEnvironment" => {
            Ok(Box::new(LocalEnvironment::new(config)))
        }
        _ => Err(value_error(format!("Unknown environment type: {spec}"))),
    }
}

#[allow(dead_code)]
fn _types(_: Option<PathBuf>, _: Option<Json>) {}

#[cfg(test)]
mod tests {
    use super::{drain_output, run_command_with_cancel};
    use std::io::{self, Read};

    struct PartialThenError(bool);

    impl Read for PartialThenError {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.0 {
                self.0 = false;
                buffer[..7].copy_from_slice(b"partial");
                Ok(7)
            } else {
                Err(io::Error::other("read failed"))
            }
        }
    }

    #[test]
    fn pipe_read_errors_keep_partial_output() {
        let (result, output) = drain_output(PartialThenError(true));
        assert_eq!(output, "partial");
        assert_eq!(result.unwrap_err().to_string(), "read failed");
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_kills_a_running_command() {
        use crate::control::CancellationToken;
        use std::{
            collections::HashMap,
            path::Path,
            thread,
            time::{Duration, Instant},
        };

        let cancellation = CancellationToken::new();
        let worker_cancellation = cancellation.clone();
        let worker = thread::spawn(move || {
            run_command_with_cancel(
                "/bin/sh",
                &["-c".into(), "sleep 30".into()],
                Path::new("/tmp"),
                &HashMap::new(),
                30,
                Some(&worker_cancellation),
                true,
            )
        });
        thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        cancellation.cancel();
        let output = worker.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(
            output
                .extra
                .as_ref()
                .and_then(|extra| extra.get("exception_type"))
                .and_then(|value| value.as_str()),
            Some("UserInterruption")
        );
    }
}
