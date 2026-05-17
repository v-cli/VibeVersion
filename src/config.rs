//! vv-specific configuration types.
//!
//! Wraps vibe-core's ConfigManager with vv-specific settings.

use serde::{Deserialize, Serialize};

/// vv project-level configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VvConfig {
    /// Interface language.
    #[serde(default = "default_language")]
    pub language: String,

    /// Directory where version snapshots are stored.
    #[serde(default = "default_snapshot_dir")]
    pub snapshot_dir: String,

    /// Whether to auto-detect and apply .vibeignore rules.
    #[serde(default = "default_true")]
    pub use_ignore_rules: bool,

    /// Maximum number of file entries per snapshot.
    pub max_files_per_snapshot: Option<usize>,

    /// Backup folder level (0=current dir, 1=parent, 2=grandparent).
    #[serde(default = "default_backup_level")]
    pub backup_level: u8,
}

impl Default for VvConfig {
    fn default() -> Self {
        Self {
            language: default_language(),
            snapshot_dir: default_snapshot_dir(),
            use_ignore_rules: default_true(),
            max_files_per_snapshot: None,
            backup_level: default_backup_level(),
        }
    }
}

fn default_language() -> String {
    "en".to_string()
}

fn default_snapshot_dir() -> String {
    ".vibe/vv/snapshots".to_string()
}

fn default_true() -> bool {
    true
}

fn default_backup_level() -> u8 {
    0
}

/// Get the current language from project/global config, explicit env, or default.
pub fn get_language() -> String {
    let manager = vibe_core::config::ConfigManager::new("vv");
    if let Ok(project_root) = std::env::current_dir() {
        let project_path = manager.project_config_path(&project_root);
        if let Some(language) = read_configured_language(&project_path) {
            return language;
        }
    }
    if let Some(global_path) = manager.global_config_path() {
        if let Some(language) = read_configured_language(&global_path) {
            return language;
        }
    }
    vibe_core::i18n::I18n::detect_locale()
}

fn read_configured_language(path: &std::path::Path) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    let value: toml::Value = toml::from_str(&content).ok()?;
    let configured = value.get("language")?.as_str()?;
    let normalized = vibe_core::i18n::I18n::normalize_language(configured);
    vibe_core::i18n::I18n::validate_language(&normalized).then_some(normalized)
}
