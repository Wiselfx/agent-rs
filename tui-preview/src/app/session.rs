use mini_swe_agent::{Json, Map};
use serde_json::json;
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

pub struct SavedLogin {
    pub config: Map,
    pub thinking: Option<String>,
}

pub fn load() -> Result<Option<SavedLogin>, String> {
    load_from(&login_path()?)
}

pub fn save(config: &Map, thinking: &str) -> Result<(), String> {
    save_to(&login_path()?, config, thinking)
}

pub fn clear() -> Result<(), String> {
    clear_from(&login_path()?)
}

pub fn login_path() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("MSWEA_TUI_LOGIN_PATH").filter(|path| !path.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    let directory = if let Some(directory) =
        env::var_os("MSWEA_GLOBAL_CONFIG_DIR").filter(|directory| !directory.is_empty())
    {
        PathBuf::from(directory)
    } else if let Some(directory) =
        env::var_os("XDG_CONFIG_HOME").filter(|directory| !directory.is_empty())
    {
        PathBuf::from(directory).join("mini-swe-agent")
    } else {
        let home = env::var_os("HOME").ok_or_else(|| "HOME is not set".to_owned())?;
        PathBuf::from(home).join(".config").join("mini-swe-agent")
    };
    Ok(directory.join("tui-login.json"))
}

fn load_from(path: &Path) -> Result<Option<SavedLogin>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not read saved login: {error}")),
    };
    reject_insecure_permissions(path)?;
    let value: Json =
        serde_json::from_str(&text).map_err(|error| format!("Invalid saved login: {error}"))?;
    let config = value
        .get("model")
        .and_then(Json::as_object)
        .cloned()
        .ok_or_else(|| "Saved login is missing its model config".to_owned())?;
    if config
        .get("model_name")
        .and_then(Json::as_str)
        .is_none_or(str::is_empty)
    {
        return Err("Saved login is missing model_name".into());
    }
    let thinking = value
        .get("thinking")
        .and_then(Json::as_str)
        .map(str::to_owned);
    Ok(Some(SavedLogin { config, thinking }))
}

fn save_to(path: &Path, config: &Map, thinking: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "Saved login path has no parent directory".to_owned())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("Could not create login directory: {error}"))?;
    let temporary = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> Result<(), String> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|error| format!("Could not open saved login: {error}"))?;
        let data = json!({"version": 1, "model": config, "thinking": thinking});
        file.write_all(&serde_json::to_vec_pretty(&data).map_err(|error| error.to_string())?)
            .map_err(|error| format!("Could not write saved login: {error}"))?;
        file.sync_all()
            .map_err(|error| format!("Could not sync saved login: {error}"))?;
        fs::rename(&temporary, path)
            .map_err(|error| format!("Could not replace saved login: {error}"))?;
        restrict_permissions(path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn clear_from(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Could not remove saved login: {error}")),
    }
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("Could not protect saved login: {error}"))
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn reject_insecure_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)
        .map_err(|error| format!("Could not inspect saved login: {error}"))?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        return Err(format!(
            "Saved login {} is accessible by other users; run chmod 600 on it or /logout",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn reject_insecure_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_login_round_trip_is_private_and_removable() {
        let directory = env::temp_dir().join(format!("agent-rs-login-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("login.json");
        let config = Map::from_iter([
            ("model_name".into(), json!("demo-model")),
            ("api_key".into(), json!("test-secret")),
        ]);
        save_to(&path, &config, "high").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let saved = load_from(&path).unwrap().unwrap();
        assert_eq!(saved.config.get("model_name"), config.get("model_name"));
        assert_eq!(saved.config.get("api_key"), config.get("api_key"));
        assert_eq!(saved.thinking.as_deref(), Some("high"));
        clear_from(&path).unwrap();
        assert!(load_from(&path).unwrap().is_none());
        let _ = fs::remove_dir_all(directory);
    }
}
