//! Version snapshot data model and operations.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use std::collections::HashMap;

/// A single version snapshot record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    /// Version identifier (e.g., "2026.04.18.01") based on VERSION
    pub id: String,

    /// Archive sequence count
    pub number: usize,

    /// User-provided description
    pub description: Option<String>,

    /// ISO 8601 timestamp
    pub timestamp: DateTime<Utc>,

    /// Total files in snapshot
    pub file_count: usize,

    /// Archive filename
    pub zip_name: String,

    /// Compressed archive size
    pub zip_size_bytes: u64,

    /// Per-file MD5 hashes for integrity verification
    pub file_hashes: HashMap<String, String>,
}

/// Collection of snapshots for a project (maps to versions.json).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SnapshotStore {
    /// Ordered list of snapshots (newest first).
    pub snapshots: Vec<Snapshot>,
}

impl SnapshotStore {
    /// Load the snapshot store from a JSON file.
    pub fn load(project_root: &std::path::Path) -> anyhow::Result<Self> {
        let path = Self::versions_file(project_root);
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = std::fs::read_to_string(&path)?;
        let store: Self = serde_json::from_str(&content)?;
        Ok(store)
    }

    /// Save the snapshot store to a JSON file.
    pub fn save(&self, project_root: &std::path::Path) -> anyhow::Result<()> {
        let path = Self::versions_file(project_root);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = serde_json::to_string_pretty(self)?;
        std::fs::write(&path, content)?;
        Ok(())
    }

    pub fn vv_dir(project_root: &std::path::Path) -> std::path::PathBuf {
        vibe_core::config::paths::project_config_dir(project_root, "vv")
    }

    pub fn versions_file(project_root: &std::path::Path) -> std::path::PathBuf {
        Self::vv_dir(project_root).join("versions.json")
    }

    pub fn snapshots_dir(project_root: &std::path::Path) -> std::path::PathBuf {
        Self::vv_dir(project_root).join("snapshots")
    }

    pub fn init_dir(project_root: &std::path::Path) -> anyhow::Result<()> {
        std::fs::create_dir_all(Self::snapshots_dir(project_root))?;
        let versions_file = Self::versions_file(project_root);
        if !versions_file.exists() {
            let store = Self::default();
            store.save(project_root)?;
        }
        Ok(())
    }

    /// Find a snapshot by id.
    pub fn find_by_id(&self, id: &str) -> Option<&Snapshot> {
        self.snapshots.iter().find(|s| s.id == id)
    }

    pub async fn create_snapshot(
        &mut self,
        project_root: &std::path::Path,
        id: &str,
        mut description: Option<String>,
        ui: &vibe_core::ui::CliUi,
    ) -> anyhow::Result<Snapshot> {
        if self.find_by_id(id).is_some() {
            anyhow::bail!("Version id '{}' already exists", id);
        }

        Self::init_dir(project_root)?;

        let rules = vibe_core::ignore::IgnoreRules::load_from_project(project_root);
        let mut files_to_pack = Vec::new();

        ui.run_with_spinner("Scanning files...", "status", || {
            for entry in walkdir::WalkDir::new(project_root)
                .into_iter()
                .filter_map(|e| e.ok())
            {
                if entry.file_type().is_file() {
                    let path = entry.path();
                    let rel_path = path.strip_prefix(project_root).unwrap();

                    // Skip .git directory (hardcoded for safety)
                    if rel_path.starts_with(".git") {
                        continue;
                    }

                    if !rules.is_ignored(rel_path) {
                        files_to_pack.push(path.to_path_buf());
                    }
                }
            }
        });

        if files_to_pack.is_empty() {
            anyhow::bail!("No files found to pack (all ignored?)");
        }

        let timestamp = Utc::now();
        let safe_id = id.replace(|c: char| !c.is_alphanumeric() && c != '.' && c != '-', "_");
        let datetime_str = timestamp.format("%Y%m%d_%H%M%S").to_string();
        let zip_filename = format!("latest_{}_{}.zip", safe_id, datetime_str);
        let zip_path = Self::snapshots_dir(project_root).join(&zip_filename);

        let mut file_hashes = HashMap::new();

        use md5::{Digest, Md5};

        let pb = ui.progress_bar(files_to_pack.len() as u64, "Creating snapshot archive...");

        let file = std::fs::File::create(&zip_path)?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        for path in files_to_pack {
            let rel_path = path
                .strip_prefix(project_root)
                .unwrap()
                .to_string_lossy()
                .replace("\\", "/");
            let mut f = std::fs::File::open(&path)?;

            let mut hasher = Md5::new();
            let mut buffer = Vec::new();
            std::io::Read::read_to_end(&mut f, &mut buffer)?;
            hasher.update(&buffer);
            let hash = hex::encode(hasher.finalize());

            zip.start_file(rel_path.clone(), options)?;
            std::io::Write::write_all(&mut zip, &buffer)?;

            file_hashes.insert(rel_path, hash);

            pb.inc(1);
        }

        zip.finish()?;
        let zip_metadata = std::fs::metadata(&zip_path)?;
        pb.finish_with_message("Archive created successfully.");

        if description.is_none() {
            let prev_hashes = self
                .snapshots
                .last()
                .map(|s| s.file_hashes.clone())
                .unwrap_or_default();
            let mut added = Vec::new();
            let mut modified = Vec::new();
            for (path, hash) in &file_hashes {
                if let Some(prev_hash) = prev_hashes.get(path) {
                    if prev_hash != hash {
                        modified.push(path.clone());
                    }
                } else {
                    added.push(path.clone());
                }
            }
            let mut deleted = Vec::new();
            for path in prev_hashes.keys() {
                if !file_hashes.contains_key(path) {
                    deleted.push(path.clone());
                }
            }
            ui.info("Generating snapshot description via AI...");
            let ai_desc =
                crate::ai::generate_description(project_root, &added, &modified, &deleted).await;

            let suggested = if let Some(desc) = ai_desc {
                desc
            } else {
                ui.warn("AI not configured.");
                format!(
                    "Added: {}, Modified: {}, Deleted: {}",
                    added.len(),
                    modified.len(),
                    deleted.len()
                )
            };

            ui.info(&format!("Suggested: {}", suggested));

            let use_suggestion = dialoguer::Confirm::new()
                .with_prompt("Use this description?")
                .default(true)
                .interact()?;

            if use_suggestion {
                description = Some(suggested);
            } else {
                let manual_input: String = dialoguer::Input::new()
                    .with_prompt("Enter description")
                    .allow_empty(true)
                    .interact_text()?;

                description = if manual_input.trim().is_empty() {
                    Some(suggested)
                } else {
                    Some(manual_input.trim().to_string())
                };
            }
        }

        let snapshot = Snapshot {
            id: id.to_string(),
            number: self.snapshots.len() + 1,
            description,
            timestamp,
            file_count: file_hashes.len(),
            zip_name: zip_filename,
            zip_size_bytes: zip_metadata.len(),
            file_hashes,
        };

        self.snapshots.push(snapshot.clone());
        self.save(project_root)?;

        Ok(snapshot)
    }
}
