//! External ZIP archive root and optional cloud-sync-folder copies.

use std::path::{Path, PathBuf};

use anyhow::Result;

/// Application name used in backup directory structure.
pub const APP_NAME: &str = "VibeVersions";

/// Resolve version ID from VERSION file or generate default.
pub fn resolve_version_id(
    project_root: &Path,
    store: &crate::snapshot::SnapshotStore,
) -> Result<String> {
    use chrono::Local;
    use regex::Regex;

    let today = Local::now().format("%Y.%m.%d.").to_string();
    if let Some(content) = crate::version_file::VersionUpdate::current(project_root)? {
        let version = content.trim();
        let daily = Regex::new(r"^\d{4}\.\d{2}\.\d{2}\.\d+$").unwrap();
        if !version.is_empty()
            && (!daily.is_match(version)
                || (version.starts_with(&today) && store.find_by_id(version).is_none()))
        {
            return Ok(version.to_string());
        }
    }
    let next = store
        .snapshots
        .iter()
        .filter_map(|s| s.id.strip_prefix(&today)?.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("Daily version counter overflow"))?;
    // Resolution is read-only; VERSION is published only after the local archive succeeds.
    Ok(format!("{today}{next:02}"))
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
    if let Some(path) = std::env::var_os("VV_ARCHIVE_ROOT") {
        return PathBuf::from(path);
    }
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
    if name.as_deref() == Some("vibeversions") {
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
    let trimmed: String = safe.trim_matches(['_', '.']).chars().take(40).collect();
    if trimmed.is_empty() {
        "project".to_string()
    } else {
        trimmed
    }
}

/// Copy the completed ZIP byte-for-byte to an explicitly configured sync folder.
/// This does not verify upload to the cloud and never deletes remote copies.
pub fn sync_to_cloud(
    archive: &Path,
    snapshot: &crate::snapshot::Snapshot,
    project_root: &Path,
    cloud_root: &Path,
) -> Result<PathBuf> {
    use std::io::Write;
    anyhow::ensure!(
        cloud_root.is_dir(),
        "Configured cloud sync folder is offline or missing"
    );
    let identity = crate::snapshot::ProjectIdentity::load(project_root)?;
    let root = crate::snapshot::absolute_path(&resolve_cloud_backup_root(cloud_root))?;
    let project = dunce::canonicalize(project_root)?;
    anyhow::ensure!(
        !root.starts_with(&project),
        "Cloud archive directory must be outside the project"
    );
    let output = root.join(&identity.store_folder);
    anyhow::ensure!(
        !std::fs::symlink_metadata(&output).is_ok_and(|m| m.file_type().is_symlink()),
        "Cloud project folder must not be a symlink"
    );
    std::fs::create_dir_all(&output)?;
    crate::snapshot::atomic_json(&output.join("project.json"), &identity)?;
    let destination = output.join(&snapshot.archive_name);
    anyhow::ensure!(
        crate::snapshot::absolute_path(archive)? != crate::snapshot::absolute_path(&destination)?,
        "Cloud copy is the local archive itself"
    );
    let mut temp = tempfile::NamedTempFile::new_in(&output)?;
    std::io::copy(&mut std::fs::File::open(archive)?, &mut temp)?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(&destination)?;
    Ok(destination)
}

/// Normalize a path (resolve, expand).
fn normalize_path(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Backup configuration loaded from project/global config.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct BackupConfig {
    pub local_backup_path: Option<String>,
    pub cloud_path: Option<String>,
    pub cloud_paths: Vec<String>,
}

impl BackupConfig {
    fn read(path: &Path) -> Result<Self> {
        use std::io::Read;
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        let mut bytes = Vec::new();
        file.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
        anyhow::ensure!(
            bytes.len() <= 1024 * 1024,
            "Backup configuration is too large"
        );
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Load explicit settings for editing without pinning an inherited global root.
    pub fn load_project(project_root: &Path) -> Result<Self> {
        Self::read(&project_root.join(".v-cli/vv/backup.json"))
    }

    /// Load effective settings; malformed configuration must not silently redirect saves.
    pub fn load(project_root: &Path) -> Result<Self> {
        let mut config = Self::load_project(project_root)?;
        if config.local_backup_path.is_none() {
            if let Some(path) = dirs::config_dir().map(|d| d.join("v-cli/vv_backup.json")) {
                config.local_backup_path = Self::read(&path)?.local_backup_path;
            }
        }
        Ok(config)
    }

    /// Save to project config file.
    pub fn save(&self, project_root: &Path) -> Result<()> {
        let config_dir = project_root.join(".v-cli").join("vv");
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
        crate::snapshot::atomic_json(&config_path, &map)?;
        Ok(())
    }

    /// Save global backup config (local_backup_path).
    pub fn save_global(&self) -> Result<()> {
        if let Some(global_dir) = dirs::config_dir() {
            let dir = global_dir.join("v-cli");
            std::fs::create_dir_all(&dir)?;
            let path = dir.join("vv_backup.json");
            let mut map = serde_json::Map::new();
            if let Some(ref lbp) = self.local_backup_path {
                map.insert(
                    "local_backup_path".to_string(),
                    serde_json::Value::String(lbp.clone()),
                );
            }
            crate::snapshot::atomic_json(&path, &map)?;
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
