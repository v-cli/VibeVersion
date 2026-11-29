//! Lightweight hook support for vv.
//!
//! Hooks are configured in `~/.v-cli/config.toml` (or `$VIBE_HOME/config.toml`):
//!
//! ```toml
//! [hooks]
//! after-save = ["echo archive saved"]
//! after-restore = [] # explicit `vv hook run` only; restore never invokes hooks
//! hooks-strict = false
//! hook-timeout-secs = 60
//! ```

use crate::snapshot::{Snapshot, SnapshotStore};
use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use vibe_core::ui::CliUi;
use wait_timeout::ChildExt;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookConfig {
    #[serde(default, rename = "after-save")]
    pub after_save: Vec<String>,
    #[serde(default, rename = "after-restore")]
    pub after_restore: Vec<String>,
    #[serde(default, rename = "hooks-strict")]
    pub hooks_strict: bool,
    #[serde(default = "default_timeout", rename = "hook-timeout-secs")]
    pub hook_timeout_secs: u64,
}

impl Default for HookConfig {
    fn default() -> Self {
        Self {
            after_save: Vec::new(),
            after_restore: Vec::new(),
            hooks_strict: false,
            hook_timeout_secs: default_timeout(),
        }
    }
}

fn default_timeout() -> u64 {
    60
}

#[derive(Debug, Clone)]
pub struct HookContext {
    pub event: String,
    pub project: String,
    pub project_path: PathBuf,
    pub version: String,
    pub label: String,
    pub snapshot_path: PathBuf,
    pub snapshots_dir: PathBuf,
    pub timestamp: String,
}

pub fn config_path() -> PathBuf {
    if let Ok(home) = env::var("VIBE_HOME") {
        PathBuf::from(home).join("config.toml")
    } else {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".v-cli")
            .join("config.toml")
    }
}

pub fn load_hook_config() -> HookConfig {
    let path = config_path();
    let Ok(content) = fs::read_to_string(path) else {
        return HookConfig::default();
    };
    let Ok(value) = toml::from_str::<toml::Value>(&content) else {
        return HookConfig::default();
    };
    value
        .get("hooks")
        .cloned()
        .and_then(|v| v.try_into::<HookConfig>().ok())
        .unwrap_or_default()
}

fn load_config_value() -> toml::Value {
    let path = config_path();
    if let Ok(content) = fs::read_to_string(path) {
        toml::from_str(&content).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    } else {
        toml::Value::Table(toml::map::Map::new())
    }
}

fn save_config_value(value: &toml::Value) -> Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, toml::to_string_pretty(value)?)?;
    Ok(())
}

fn hook_array_name(event: &str) -> Result<&'static str> {
    match event {
        "after-save" => Ok("after-save"),
        "after-restore" => Ok("after-restore"),
        _ => bail!(
            "unsupported hook event '{}'. Use after-save or after-restore",
            event
        ),
    }
}

pub fn list_hooks(ui: &CliUi) {
    let cfg = load_hook_config();
    ui.section("Hooks", "🪝");
    println!("  hooks-strict: {}", cfg.hooks_strict);
    println!("  hook-timeout-secs: {}", cfg.hook_timeout_secs);
    print_event("after-save", &cfg.after_save);
    print_event("after-restore", &cfg.after_restore);
}

fn print_event(event: &str, hooks: &[String]) {
    println!("\n  {}:", event);
    if hooks.is_empty() {
        println!("    (none)");
    } else {
        for (i, hook) in hooks.iter().enumerate() {
            println!("    {}. {}", i + 1, hook);
        }
    }
}

pub fn add_hook(event: &str, cmd: &str, ui: &CliUi) -> Result<()> {
    let key = hook_array_name(event)?;
    let mut value = load_config_value();
    let root = value
        .as_table_mut()
        .ok_or_else(|| anyhow!("config root must be a TOML table"))?;
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
    let hooks_table = hooks
        .as_table_mut()
        .ok_or_else(|| anyhow!("[hooks] must be a TOML table"))?;
    let arr = hooks_table
        .entry(key)
        .or_insert_with(|| toml::Value::Array(Vec::new()));
    let arr = arr
        .as_array_mut()
        .ok_or_else(|| anyhow!("hooks.{} must be an array", key))?;
    arr.push(toml::Value::String(cmd.to_string()));
    hooks_table
        .entry("hooks-strict")
        .or_insert(toml::Value::Boolean(false));
    hooks_table
        .entry("hook-timeout-secs")
        .or_insert(toml::Value::Integer(60));
    save_config_value(&value)?;
    ui.success(&format!("Added {} hook: {}", event, cmd));
    Ok(())
}

pub fn remove_hook(event: &str, index: usize, ui: &CliUi) -> Result<()> {
    if index == 0 {
        bail!("hook index is 1-based");
    }
    let key = hook_array_name(event)?;
    let mut value = load_config_value();
    let arr = value
        .get_mut("hooks")
        .and_then(|v| v.as_table_mut())
        .and_then(|t| t.get_mut(key))
        .and_then(|v| v.as_array_mut())
        .ok_or_else(|| anyhow!("no hooks configured for {}", event))?;
    if index > arr.len() {
        bail!("hook index {} out of range", index);
    }
    let removed = arr.remove(index - 1);
    save_config_value(&value)?;
    ui.success(&format!(
        "Removed {} hook #{}: {}",
        event,
        index,
        removed.as_str().unwrap_or("")
    ));
    Ok(())
}

pub fn run_event(event: &str, ctx: &HookContext, ui: &CliUi) -> Result<()> {
    let cfg = load_hook_config();
    let hooks = match event {
        "after-save" => cfg.after_save,
        "after-restore" => cfg.after_restore,
        _ => bail!("unsupported hook event '{}'", event),
    };
    if hooks.is_empty() {
        return Ok(());
    }

    ui.info(&format!("↳ Running hook: {}", event));
    let mut failed = Vec::new();
    for cmd in hooks {
        match run_one(&cmd, ctx, cfg.hook_timeout_secs) {
            Ok(()) => ui.success(&format!("hook ok: {}", cmd)),
            Err(e) => {
                ui.warn(&format!("hook failed: {} ({})", cmd, e));
                failed.push(format!("{}: {}", cmd, e));
            }
        }
    }

    if cfg.hooks_strict && !failed.is_empty() {
        bail!("strict hook failure: {}", failed.join("; "));
    }
    Ok(())
}

fn run_one(cmd: &str, ctx: &HookContext, timeout_secs: u64) -> Result<()> {
    let mut command = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", cmd]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", cmd]);
        c
    };

    let mut child = command
        .env("VV_PROJECT", &ctx.project)
        .env("VV_PROJECT_PATH", &ctx.project_path)
        .env("VV_VERSION", &ctx.version)
        .env("VV_LABEL", &ctx.label)
        .env("VV_SNAPSHOT_PATH", &ctx.snapshot_path)
        .env("VV_SNAPSHOT_FORMAT", "zip")
        .env("VV_ARCHIVE_PATH", &ctx.snapshot_path)
        .env("VV_SNAPSHOTS_DIR", &ctx.snapshots_dir)
        .env("VV_TIMESTAMP", &ctx.timestamp)
        .env("VV_EVENT", &ctx.event)
        .spawn()?;

    let timeout = Duration::from_secs(timeout_secs.max(1));
    match child.wait_timeout(timeout)? {
        Some(status) if status.success() => Ok(()),
        Some(status) => bail!("exit status {}", status),
        None => {
            child.kill().ok();
            child.wait().ok();
            bail!("timed out after {}s", timeout_secs)
        }
    }
}

pub fn context_for_snapshot(
    event: &str,
    project_root: &Path,
    snapshot: &Snapshot,
) -> Result<HookContext> {
    let project_path =
        dunce::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let project = project_path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let snapshots_dir = SnapshotStore::snapshots_dir(project_root)?;
    let snapshot_path = SnapshotStore::archive_path(project_root, snapshot)?;
    Ok(HookContext {
        event: event.to_string(),
        project,
        project_path,
        version: snapshot.id.clone(),
        label: snapshot.description.clone().unwrap_or_default(),
        snapshot_path,
        snapshots_dir,
        timestamp: Utc::now().to_rfc3339(),
    })
}

pub fn run_latest(event: &str, ui: &CliUi) -> Result<()> {
    hook_array_name(event)?;
    let current_dir = env::current_dir()?;
    let store = SnapshotStore::load(&current_dir)?;
    let snapshot = store
        .snapshots
        .last()
        .ok_or_else(|| anyhow!("no vv versions found. Run `vv save` first."))?;
    let ctx = context_for_snapshot(event, &current_dir, snapshot)?;
    run_event(event, &ctx, ui)
}
