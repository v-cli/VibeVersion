//! Backup management: local Documents backup + cloud sync.
//!
//! Mirrors the Python vv/cloud.py module with three-tier backup:
//! 1. Project `.vibe/vv/snapshots/`
//! 2. Local Documents/vibe-version/{project}/
//! 3. Cloud drive Documents/vibe-version/{project}/

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// Application name used in backup directory structure.
pub const APP_NAME: &str = "vibe-version";

/// Resolve version ID from VERSION file or generate default.
pub fn resolve_version_id(project_root: &Path, store: &crate::snapshot::SnapshotStore) -> String {
    use chrono::Local;
    use regex::Regex;

    let version_path = project_root.join("VERSION");
    let today = Local::now().format("%Y.%m.%d.").to_string();

    if let Ok(content) = std::fs::read_to_string(&version_path) {
        let ver = content.trim();
        if !ver.is_empty() {
            // Check if it's a daily version format (YYYY.MM.DD.NN)
            let daily_re = Regex::new(r"^\d{4}\.\d{2}\.\d{2}\.\d{2}$").unwrap();
            if daily_re.is_match(ver) {
                // If not today's date, generate new version for today
                if !ver.starts_with(&today) {
                    let count = store
                        .snapshots
                        .iter()
                        .filter(|s| s.id.starts_with(&today))
                        .count();
                    let new_id = format!("{}{:02}", today, count + 1);
                    // Update VERSION file
                    std::fs::write(&version_path, format!("{}\n", new_id)).ok();
                    return new_id;
                }
                // Same day, check if version already exists and increment
                if store.find_by_id(ver).is_some() {
                    let count = store
                        .snapshots
                        .iter()
                        .filter(|s| s.id.starts_with(&today))
                        .count();
                    let new_id = format!("{}{:02}", today, count + 1);
                    std::fs::write(&version_path, format!("{}\n", new_id)).ok();
                    return new_id;
                }
                return ver.to_string();
            }
            // Custom version format, use as-is
            return ver.to_string();
        }
    }

    // Generate new daily version
    let count = store
        .snapshots
        .iter()
        .filter(|s| s.id.starts_with(&today))
        .count();
    let new_id = format!("{}{:02}", today, count + 1);
    std::fs::write(&version_path, format!("{}\n", new_id)).ok();
    new_id
}

/// Extract folder name at specified level from project path.
/// Level 0: project folder (for example, VibeCommand)
/// Level 1: workspace folder (for example, _v-cli_)
/// Level 2: parent folder (for example, _DevOps_)
pub fn get_folder_name_at_level(project_root: &Path, level: u8) -> String {
    let components: Vec<_> = project_root.components().collect();
    if components.is_empty() {
        return "unknown".to_string();
    }

    let idx = components.len().saturating_sub(1 + level as usize);
    components
        .get(idx)
        .and_then(|c| c.as_os_str().to_str())
        .unwrap_or("unknown")
        .to_string()
}

/// Get backup level from project config.
fn get_backup_level(project_root: &Path) -> u8 {
    let manager = vibe_core::config::ConfigManager::new("vv");
    if let Ok(Some(cfg)) = manager.load_merged::<crate::config::VvConfig>(Some(project_root)) {
        cfg.backup_level
    } else {
        0
    }
}

/// Cloud drive candidates: (display_name, candidate_paths)
fn cloud_candidates() -> Vec<(&'static str, Vec<PathBuf>)> {
    let home = dirs::home_dir().unwrap_or_default();
    let mut candidates = Vec::new();

    // OneDrive
    let mut onedrive_paths = vec![home.join("OneDrive"), home.join("OneDrive - Personal")];
    if let Ok(val) = std::env::var("OneDrive") {
        if !val.is_empty() {
            onedrive_paths.push(PathBuf::from(val));
        }
    }
    if let Ok(val) = std::env::var("OneDriveConsumer") {
        if !val.is_empty() {
            onedrive_paths.push(PathBuf::from(val));
        }
    }
    candidates.push(("OneDrive", onedrive_paths));

    // Dropbox
    candidates.push(("Dropbox", vec![home.join("Dropbox")]));

    // Google Drive
    candidates.push((
        "Google Drive",
        vec![
            home.join("Google Drive"),
            home.join("GoogleDrive"),
            home.join("Google Drive").join("My Drive"),
        ],
    ));

    // iCloud Drive
    candidates.push((
        "iCloud Drive",
        vec![
            home.join("Library")
                .join("Mobile Documents")
                .join("com~apple~CloudDocs"),
            home.join("iCloud Drive"),
        ],
    ));

    // Cloud drives popular in China
    candidates.push((
        "Baidu Netdisk",
        vec![
            home.join("BaiduSyncdisk"),
            home.join("\u{767e}\u{5ea6}\u{7f51}\u{76d8}"),
        ],
    ));
    candidates.push((
        "Aliyun Drive",
        vec![
            home.join("AliyunDrive"),
            home.join("\u{963f}\u{91cc}\u{4e91}\u{76d8}"),
        ],
    ));
    candidates.push((
        "Nutstore",
        vec![home.join("Nutstore"), home.join("\u{575a}\u{679c}\u{4e91}")],
    ));

    // Other
    candidates.push(("Nextcloud", vec![home.join("Nextcloud")]));
    candidates.push(("Syncthing", vec![home.join("Sync")]));

    candidates
}

/// Detect cloud drives available on this machine.
pub fn detect_cloud_drives() -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    for (name, paths) in cloud_candidates() {
        for path in paths {
            let raw = path.to_string_lossy().to_string();
            if raw.is_empty() || raw == "." {
                continue;
            }
            let normalized = normalize_path(&path);
            if normalized.exists() && normalized.is_dir() {
                let key = normalized.to_string_lossy().to_lowercase();
                if !seen.contains(&key) {
                    found.push((name.to_string(), normalized));
                    seen.insert(key);
                }
                break;
            }
        }
    }
    found
}

/// Get the system Documents directory.
pub fn documents_dir() -> PathBuf {
    dirs::document_dir().unwrap_or_else(|| {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Documents")
    })
}

/// Get the default local backup root.
pub fn default_local_backup_root() -> PathBuf {
    documents_dir().join(APP_NAME)
}

/// Resolve the local backup root from config or default.
pub fn resolve_local_backup_root(config: &BackupConfig) -> PathBuf {
    if let Some(ref path) = config.local_backup_path {
        if !path.is_empty() {
            return normalize_path(&PathBuf::from(path));
        }
    }
    default_local_backup_root()
}

/// Resolve the cloud backup root directory.
pub fn resolve_cloud_backup_root(cloud_root: &Path) -> PathBuf {
    let name = cloud_root
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase());
    if name.as_deref() == Some(APP_NAME) {
        return cloud_root.to_path_buf();
    }
    if name.as_deref() == Some("documents") {
        return cloud_root.join(APP_NAME);
    }
    cloud_root.join("Documents").join(APP_NAME)
}

/// Get the configured cloud root from project config.
pub fn get_configured_cloud(config: &BackupConfig) -> Option<PathBuf> {
    if let Some(ref path) = config.cloud_path {
        if !path.is_empty() {
            let p = normalize_path(&PathBuf::from(path));
            if p.exists() && p.is_dir() {
                return Some(p);
            }
        }
    }
    None
}

/// Sanitize a string for use as a filename/directory name.
pub fn sanitize_for_filename(value: &str) -> String {
    let safe: String = value
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = safe.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "project".to_string()
    } else {
        trimmed
    }
}

/// Copy a zip file to the local backup directory with configured level folder name.
pub fn sync_to_local(
    zip_path: &Path,
    project_root: &Path,
    _version_id: &str,
    local_root: &Path,
) -> Result<PathBuf> {
    let level = get_backup_level(project_root);
    let folder_name = get_folder_name_at_level(project_root, level);

    let dest_dir = normalize_path(local_root).join(&folder_name);
    std::fs::create_dir_all(&dest_dir)
        .with_context(|| format!("Failed to create local backup dir: {}", dest_dir.display()))?;
    let dest = dest_dir.join(zip_path.file_name().unwrap_or_default());
    std::fs::copy(zip_path, &dest)
        .with_context(|| format!("Failed to copy to local backup: {}", dest.display()))?;
    Ok(dest)
}

/// Copy a zip file to the cloud backup directory with configured level folder name.
pub fn sync_to_cloud(
    zip_path: &Path,
    project_root: &Path,
    _version_id: &str,
    cloud_root: &Path,
) -> Result<PathBuf> {
    let level = get_backup_level(project_root);
    let folder_name = get_folder_name_at_level(project_root, level);

    let backup_root = resolve_cloud_backup_root(cloud_root);
    let dest_dir = backup_root.join(&folder_name);

    std::fs::create_dir_all(&dest_dir)
        .with_context(|| format!("Failed to create cloud backup dir: {}", dest_dir.display()))?;
    let dest = dest_dir.join(zip_path.file_name().unwrap_or_default());
    std::fs::copy(zip_path, &dest)
        .with_context(|| format!("Failed to copy to cloud backup: {}", dest.display()))?;
    Ok(dest)
}

/// Normalize a path (resolve, expand).
fn normalize_path(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Backup configuration loaded from project/global config.
#[derive(Debug, Clone, Default)]
pub struct BackupConfig {
    pub local_backup_path: Option<String>,
    pub cloud_path: Option<String>,
    pub cloud_paths: Vec<String>,
}

impl BackupConfig {
    /// Load from project config file (.vibe/vv/backup.json).
    pub fn load(project_root: &Path) -> Self {
        let config_path = project_root.join(".vibe").join("vv").join("backup.json");
        if config_path.exists() {
            if let Ok(content) = std::fs::read_to_string(&config_path) {
                if let Ok(map) =
                    serde_json::from_str::<HashMap<String, serde_json::Value>>(&content)
                {
                    return Self {
                        local_backup_path: map
                            .get("local_backup_path")
                            .and_then(|v| v.as_str())
                            .map(String::from),
                        cloud_path: map
                            .get("cloud_path")
                            .and_then(|v| v.as_str())
                            .map(String::from),
                        cloud_paths: map
                            .get("cloud_paths")
                            .and_then(|v| v.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(String::from))
                                    .collect()
                            })
                            .unwrap_or_default(),
                    };
                }
            }
        }

        // Also check global config
        let global_path = dirs::config_dir().map(|d| d.join("vibe").join("vv_backup.json"));
        if let Some(gp) = global_path {
            if gp.exists() {
                if let Ok(content) = std::fs::read_to_string(&gp) {
                    if let Ok(map) =
                        serde_json::from_str::<HashMap<String, serde_json::Value>>(&content)
                    {
                        return Self {
                            local_backup_path: map
                                .get("local_backup_path")
                                .and_then(|v| v.as_str())
                                .map(String::from),
                            cloud_path: None,
                            cloud_paths: Vec::new(),
                        };
                    }
                }
            }
        }

        Self::default()
    }

    /// Save to project config file.
    pub fn save(&self, project_root: &Path) -> Result<()> {
        let config_dir = project_root.join(".vibe").join("vv");
        std::fs::create_dir_all(&config_dir)?;
        let config_path = config_dir.join("backup.json");
        let mut map = serde_json::Map::new();
        if let Some(ref lbp) = self.local_backup_path {
            map.insert(
                "local_backup_path".to_string(),
                serde_json::Value::String(lbp.clone()),
            );
        }
        if let Some(ref cp) = self.cloud_path {
            map.insert(
                "cloud_path".to_string(),
                serde_json::Value::String(cp.clone()),
            );
        }
        if !self.cloud_paths.is_empty() {
            map.insert(
                "cloud_paths".to_string(),
                serde_json::Value::Array(
                    self.cloud_paths
                        .iter()
                        .map(|s| serde_json::Value::String(s.clone()))
                        .collect(),
                ),
            );
        }
        let content = serde_json::to_string_pretty(&map)?;
        std::fs::write(&config_path, content)?;
        Ok(())
    }

    /// Save global backup config (local_backup_path).
    pub fn save_global(&self) -> Result<()> {
        if let Some(global_dir) = dirs::config_dir() {
            let dir = global_dir.join("vibe");
            std::fs::create_dir_all(&dir)?;
            let path = dir.join("vv_backup.json");
            let mut map = serde_json::Map::new();
            if let Some(ref lbp) = self.local_backup_path {
                map.insert(
                    "local_backup_path".to_string(),
                    serde_json::Value::String(lbp.clone()),
                );
            }
            let content = serde_json::to_string_pretty(&map)?;
            std::fs::write(&path, content)?;
        }
        Ok(())
    }

    /// Get managed cloud paths (cloud_paths + active cloud_path).
    pub fn managed_cloud_paths(&self) -> Vec<String> {
        let mut paths = self.cloud_paths.clone();
        if let Some(ref active) = self.cloud_path {
            if !active.is_empty() {
                let active_lower = active.to_lowercase();
                if !paths.iter().any(|p| p.to_lowercase() == active_lower) {
                    paths.push(active.clone());
                }
            }
        }
        paths
    }

    /// Set the active cloud path (also adds to managed list).
    pub fn set_cloud_path(&mut self, path: &Path) -> Result<()> {
        let resolved = normalize_path(path);
        if !resolved.exists() || !resolved.is_dir() {
            anyhow::bail!(
                "Path does not exist or is not a directory: {}",
                resolved.display()
            );
        }
        let path_str = resolved.to_string_lossy().to_string();
        let lower = path_str.to_lowercase();
        if !self.cloud_paths.iter().any(|p| p.to_lowercase() == lower) {
            self.cloud_paths.push(path_str.clone());
        }
        self.cloud_path = Some(path_str);
        Ok(())
    }

    /// Resolve a cloud path query (by index or prefix match).
    pub fn resolve_managed_cloud_path(&self, query: &str) -> Result<String> {
        let paths = self.managed_cloud_paths();
        let q = query.trim();
        if q.is_empty() {
            anyhow::bail!("Empty cloud path query");
        }

        // Index-based lookup
        if let Ok(idx) = q.parse::<usize>() {
            if idx >= 1 && idx <= paths.len() {
                return Ok(paths[idx - 1].clone());
            }
        }

        // Exact match
        if let Some(found) = paths.iter().find(|p| *p == q) {
            return Ok(found.clone());
        }

        // Prefix match
        let matched: Vec<_> = paths
            .iter()
            .filter(|p| p.to_lowercase().starts_with(&q.to_lowercase()))
            .collect();
        match matched.len() {
            0 => anyhow::bail!("Cloud path not found: {}", query),
            1 => Ok(matched[0].clone()),
            _ => anyhow::bail!("Ambiguous cloud path query: {}", query),
        }
    }
}

/// Format a byte size to human-readable string.
pub fn format_size(size_bytes: u64) -> String {
    if size_bytes < 1024 {
        format!("{} B", size_bytes)
    } else if size_bytes < 1024 * 1024 {
        format!("{:.1} KB", size_bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", size_bytes as f64 / (1024.0 * 1024.0))
    }
}
