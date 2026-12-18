use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde_json::{Map, Value, json};

const HOOK_EVENTS: [&str; 2] = ["SessionStart", "Stop"];
const HOOK_COMMAND: &str = "trail hook";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookTarget {
    Claude,
    Codex,
}

impl HookTarget {
    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
        }
    }

    pub fn config_path(self) -> Result<PathBuf, String> {
        match self {
            Self::Claude => {
                let base = env_dir("CLAUDE_CONFIG_DIR")
                    .or_else(|| dirs::home_dir().map(|h| h.join(".claude")))
                    .ok_or_else(|| "could not locate home directory".to_string())?;
                Ok(base.join("settings.json"))
            }
            Self::Codex => {
                let base = env_dir("CODEX_HOME")
                    .or_else(|| dirs::home_dir().map(|h| h.join(".codex")))
                    .ok_or_else(|| "could not locate home directory".to_string())?;
                Ok(base.join("hooks.json"))
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum InstallOutcome {
    Installed,
    AlreadyInstalled,
}

#[derive(Debug, PartialEq, Eq)]
pub enum UninstallOutcome {
    Removed,
    NotInstalled,
}

/// Returns the standalone hook configuration snippet for Claude Code or Codex.
pub fn snippet_json() -> String {
    serde_json::to_string_pretty(&json!({
        "hooks": {
            "SessionStart": [trail_hook_group()],
            "Stop": [trail_hook_group()]
        }
    }))
    .expect("hook snippet always serializes")
}

/// Merges Trail's `SessionStart` and `Stop` hooks into `path` without touching
/// unrelated keys or duplicating existing Trail hooks.
pub fn install_file(path: &Path) -> Result<InstallOutcome, String> {
    let mut root = read_json_object(path, true)?;
    let hooks = ensure_object_field(&mut root, "hooks", path)?;

    let mut changed = false;
    for event in HOOK_EVENTS {
        let groups = ensure_array_field(hooks, event, path)?;
        if !has_trail_hook(groups) {
            groups.push(trail_hook_group());
            changed = true;
        }
    }

    if !changed {
        return Ok(InstallOutcome::AlreadyInstalled);
    }

    write_json_atomic(path, &Value::Object(root))?;
    Ok(InstallOutcome::Installed)
}

/// Removes Trail's `SessionStart` and `Stop` hook entries from `path`, leaving
/// all other hooks and settings intact.
pub fn uninstall_file(path: &Path) -> Result<UninstallOutcome, String> {
    let Some(mut root) = read_json_object_if_exists(path)? else {
        return Ok(UninstallOutcome::NotInstalled);
    };
    let Some(hooks_val) = root.get_mut("hooks") else {
        return Ok(UninstallOutcome::NotInstalled);
    };
    let Some(hooks) = hooks_val.as_object_mut() else {
        return Err(format!(
            "{}: expected \"hooks\" to be a JSON object",
            path.display()
        ));
    };

    let mut changed = false;
    for event in HOOK_EVENTS {
        let Some(groups_val) = hooks.get_mut(event) else {
            continue;
        };
        let Some(groups) = groups_val.as_array_mut() else {
            return Err(format!(
                "{}: expected \"hooks.{event}\" to be a JSON array",
                path.display()
            ));
        };

        let mut i = 0;
        while i < groups.len() {
            let mut drop_group = false;
            if let Some(group_obj) = groups[i].as_object_mut()
                && let Some(inner) = group_obj.get_mut("hooks").and_then(Value::as_array_mut)
            {
                let before = inner.len();
                inner.retain(|entry| !is_trail_hook_entry(entry));
                if inner.len() != before {
                    changed = true;
                    if inner.is_empty() {
                        drop_group = true;
                    }
                }
            }
            if drop_group {
                groups.remove(i);
            } else {
                i += 1;
            }
        }

        if groups.is_empty() {
            hooks.remove(event);
        }
    }

    if !changed {
        return Ok(UninstallOutcome::NotInstalled);
    }

    if hooks.is_empty() {
        root.remove("hooks");
    }

    write_json_atomic(path, &Value::Object(root))?;
    Ok(UninstallOutcome::Removed)
}

fn trail_hook_group() -> Value {
    json!({
        "hooks": [
            {
                "type": "command",
                "command": HOOK_COMMAND
            }
        ]
    })
}

fn has_trail_hook(groups: &[Value]) -> bool {
    groups.iter().any(|group| {
        group
            .get("hooks")
            .and_then(Value::as_array)
            .is_some_and(|entries| entries.iter().any(is_trail_hook_entry))
    })
}

fn is_trail_hook_entry(entry: &Value) -> bool {
    let Some(obj) = entry.as_object() else {
        return false;
    };
    if obj.get("type").and_then(Value::as_str) != Some("command") {
        return false;
    }
    let Some(command) = obj.get("command").and_then(Value::as_str) else {
        return false;
    };
    let trimmed = command.trim();
    trimmed == HOOK_COMMAND || trimmed.starts_with("trail hook ")
}

fn read_json_object(path: &Path, allow_missing: bool) -> Result<Map<String, Value>, String> {
    match read_json_object_if_exists(path)? {
        Some(map) => Ok(map),
        None if allow_missing => Ok(Map::new()),
        None => Err(format!("could not read {}: file not found", path.display())),
    }
}

fn read_json_object_if_exists(path: &Path) -> Result<Option<Map<String, Value>>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("could not read {}: {err}", path.display())),
    };

    if text.trim().is_empty() {
        return Ok(Some(Map::new()));
    }

    let value: Value = serde_json::from_str(&text)
        .map_err(|err| format!("invalid JSON in {}: {err}", path.display()))?;
    match value {
        Value::Object(map) => Ok(Some(map)),
        _ => Err(format!(
            "{}: expected a top-level JSON object",
            path.display()
        )),
    }
}

fn ensure_object_field<'a>(
    map: &'a mut Map<String, Value>,
    key: &str,
    path: &Path,
) -> Result<&'a mut Map<String, Value>, String> {
    let entry = map
        .entry(key.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    entry
        .as_object_mut()
        .ok_or_else(|| format!("{}: expected \"{key}\" to be a JSON object", path.display()))
}

fn ensure_array_field<'a>(
    map: &'a mut Map<String, Value>,
    key: &str,
    path: &Path,
) -> Result<&'a mut Vec<Value>, String> {
    let entry = map
        .entry(key.to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    entry.as_array_mut().ok_or_else(|| {
        format!(
            "{}: expected \"hooks.{key}\" to be a JSON array",
            path.display()
        )
    })
}

/// Follows symlinks (including dangling ones) so dotfiles symlinks are never replaced
/// with regular files.
fn resolve_write_target(path: &Path) -> Result<PathBuf, String> {
    let mut current = path.to_path_buf();
    for _ in 0..32 {
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let link_target = fs::read_link(&current).map_err(|err| {
                    format!("could not read symlink {}: {err}", current.display())
                })?;
                current = if link_target.is_absolute() {
                    link_target
                } else {
                    current
                        .parent()
                        .unwrap_or_else(|| Path::new(""))
                        .join(link_target)
                };
            }
            Ok(_) => return Ok(current),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(current),
            Err(err) => {
                return Err(format!("could not inspect {}: {err}", current.display()));
            }
        }
    }
    Err(format!(
        "too many levels of symbolic links at {}",
        path.display()
    ))
}

fn write_json_atomic(path: &Path, value: &Value) -> Result<(), String> {
    let target = resolve_write_target(path)?;
    let parent = target
        .parent()
        .ok_or_else(|| format!("invalid config path: {}", target.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("could not create {}: {err}", parent.display()))?;

    let mut content = serde_json::to_string_pretty(value)
        .map_err(|err| format!("could not serialize JSON: {err}"))?;
    content.push('\n');

    #[cfg(unix)]
    let existing_mode = {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(&target)
            .ok()
            .map(|meta| meta.permissions().mode() & 0o777)
    };

    let tmp = parent.join(format!(".trail-hooks-{}.tmp", uuid::Uuid::new_v4()));
    let write_res = (|| -> io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        file.write_all(content.as_bytes())?;
        #[cfg(unix)]
        if let Some(mode) = existing_mode {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        file.sync_all()
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("could not write {}: {err}", target.display()));
    }
    if let Err(err) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("could not update {}: {err}", target.display()));
    }
    Ok(())
}

fn env_dir(var: &str) -> Option<PathBuf> {
    env::var_os(var)
        .filter(|val| !val.is_empty())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("trail-hooks-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn install_creates_file_is_idempotent_and_uninstall_cleans_up() {
        let dir = TempDir::new();
        let path = dir.0.join("nested").join("settings.json");

        assert_eq!(install_file(&path).unwrap(), InstallOutcome::Installed);
        assert_eq!(
            install_file(&path).unwrap(),
            InstallOutcome::AlreadyInstalled
        );

        let parsed: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(parsed["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert_eq!(
            parsed["hooks"]["Stop"][0]["hooks"][0]["command"],
            "trail hook"
        );

        assert_eq!(uninstall_file(&path).unwrap(), UninstallOutcome::Removed);
        assert_eq!(
            uninstall_file(&path).unwrap(),
            UninstallOutcome::NotInstalled
        );

        let after: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(after, json!({}));
    }

    #[test]
    fn install_and_uninstall_preserve_unrelated_settings_and_hooks() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        fs::write(
            &path,
            serde_json::to_string_pretty(&json!({
                "theme": "dark",
                "hooks": {
                    "Stop": [
                        {
                            "hooks": [
                                {"type": "command", "command": "echo user-hook"}
                            ]
                        }
                    ],
                    "PreToolUse": [
                        {
                            "matcher": "Bash",
                            "hooks": [
                                {"type": "command", "command": "echo guard"}
                            ]
                        }
                    ]
                }
            }))
            .unwrap(),
        )
        .unwrap();

        assert_eq!(install_file(&path).unwrap(), InstallOutcome::Installed);
        let mid: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(mid["theme"], "dark");
        assert_eq!(mid["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(mid["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        assert_eq!(mid["hooks"]["PreToolUse"].as_array().unwrap().len(), 1);

        assert_eq!(uninstall_file(&path).unwrap(), UninstallOutcome::Removed);
        let after: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(after["theme"], "dark");
        assert_eq!(after["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert_eq!(
            after["hooks"]["Stop"][0]["hooks"][0]["command"],
            "echo user-hook"
        );
        assert!(after["hooks"].get("SessionStart").is_none());
        assert_eq!(after["hooks"]["PreToolUse"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn install_refuses_corrupt_or_wrong_shape_json_without_overwriting() {
        let dir = TempDir::new();
        let bad = dir.0.join("bad.json");
        fs::write(&bad, "{ not valid json").unwrap();
        assert!(install_file(&bad).is_err());
        assert_eq!(fs::read_to_string(&bad).unwrap(), "{ not valid json");

        let wrong_hooks = dir.0.join("wrong.json");
        fs::write(&wrong_hooks, r#"{"hooks": []}"#).unwrap();
        assert!(install_file(&wrong_hooks).is_err());
        assert_eq!(
            fs::read_to_string(&wrong_hooks).unwrap(),
            r#"{"hooks": []}"#
        );
    }

    #[test]
    fn uninstall_on_missing_file_does_not_create_it() {
        let dir = TempDir::new();
        let missing = dir.0.join("missing.json");
        assert_eq!(
            uninstall_file(&missing).unwrap(),
            UninstallOutcome::NotInstalled
        );
        assert!(!missing.exists());
    }

    #[cfg(unix)]
    #[test]
    fn install_updates_symlink_target_without_replacing_symlink() {
        let dir = TempDir::new();
        let real = dir.0.join("real-settings.json");
        let link = dir.0.join("settings.json");
        fs::write(&real, "{\"theme\":\"dark\"}\n").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        assert_eq!(install_file(&link).unwrap(), InstallOutcome::Installed);
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let parsed: Value = serde_json::from_str(&fs::read_to_string(&real).unwrap()).unwrap();
        assert_eq!(parsed["theme"], "dark");
        assert_eq!(parsed["hooks"]["Stop"].as_array().unwrap().len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn install_follows_dangling_symlink_and_preserves_file_mode() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        let target = dir.0.join("dotfiles").join("hooks.json");
        let link = dir.0.join("hooks.json");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        assert_eq!(install_file(&link).unwrap(), InstallOutcome::Installed);
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(target.exists());
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );

        fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(uninstall_file(&link).unwrap(), UninstallOutcome::Removed);
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}
