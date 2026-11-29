//! External, self-contained ZIP snapshots. The index is rebuildable, not authoritative.

use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Utc};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;

pub const SNAPSHOT_MANIFEST: &str = "manifest.json";
pub const SNAPSHOT_FILES_DIR: &str = "files";
const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
const MAX_FILES: usize = 100_000;
const MAX_TOTAL_BYTES: u64 = 100 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectIdentity {
    pub project_id: String,
    pub name: String,
    pub store_folder: String,
}

impl ProjectIdentity {
    pub fn load(project: &Path) -> Result<Self> {
        let identity: Self = serde_json::from_slice(
            &read_bounded(&Self::path(project))
                .context("Project not initialized. Run `vv init` first.")?,
        )?;
        Uuid::parse_str(&identity.project_id).context("Invalid vv project ID")?;
        safe_component(&identity.store_folder)?;
        Ok(identity)
    }

    pub fn path(project: &Path) -> PathBuf {
        project.join(".v-cli/vv/project.json")
    }

    pub fn init(project: &Path) -> Result<Self> {
        if Self::path(project).exists() {
            return Self::load(project);
        }
        let name = project
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let project_id = Uuid::new_v4().to_string();
        let identity = Self {
            store_folder: format!(
                "{}--{}",
                crate::backup::sanitize_for_filename(&name),
                project_id
            ),
            project_id,
            name,
        };
        fs::create_dir_all(project.join(".v-cli/vv"))?;
        let mut file = tempfile::NamedTempFile::new_in(project.join(".v-cli/vv"))?;
        file.write_all(&serde_json::to_vec_pretty(&identity)?)?;
        file.as_file().sync_all()?;
        match file.persist_noclobber(Self::path(project)) {
            Ok(_) => Ok(identity),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Self::load(project),
            Err(e) => Err(e.error.into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub id: String,
    pub number: usize,
    pub description: Option<String>,
    pub timestamp: DateTime<Utc>,
    pub file_count: usize,
    pub archive_name: String,
    pub total_size_bytes: u64,
    pub manifest_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotManifest {
    pub schema_version: u32,
    pub state: String,
    pub project_id: String,
    pub project: String,
    pub version: String,
    pub description: Option<String>,
    pub timestamp: DateTime<Utc>,
    pub file_count: usize,
    pub total_size_bytes: u64,
    pub files_root: String,
    pub file_hashes: BTreeMap<String, String>,
    pub file_sizes: BTreeMap<String, u64>,
    pub executable_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SnapshotStore {
    pub project_id: String,
    pub snapshots: Vec<Snapshot>,
    #[serde(skip)]
    pub warnings: Vec<String>,
}

impl SnapshotStore {
    pub fn snapshots_dir(project: &Path) -> Result<PathBuf> {
        let root =
            crate::backup::resolve_local_backup_root(&crate::backup::BackupConfig::load(project)?);
        let root = absolute_path(&root)?;
        let project = dunce::canonicalize(project)?;
        ensure!(
            !root.starts_with(&project),
            "Archive root must be outside the saved project"
        );
        let identity = ProjectIdentity::load(&project)?;
        let dir = root.join(identity.store_folder);
        ensure!(
            !fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink()),
            "Project archive folder must not be a symlink"
        );
        Ok(dir)
    }

    pub fn versions_file(project: &Path) -> Result<PathBuf> {
        Ok(Self::snapshots_dir(project)?.join("index.json"))
    }

    pub fn archive_path(project: &Path, snapshot: &Snapshot) -> Result<PathBuf> {
        safe_component(&snapshot.archive_name)?;
        Ok(Self::snapshots_dir(project)?.join(&snapshot.archive_name))
    }

    pub fn init_dir(project: &Path) -> Result<()> {
        ProjectIdentity::init(project)?;
        let dir = Self::snapshots_dir(project)?;
        ensure!(
            !fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink()),
            "Project archive folder must not be a symlink"
        );
        fs::create_dir_all(&dir)?;
        let identity = ProjectIdentity::load(project)?;
        let external = dir.join("project.json");
        if external.exists() {
            let other: ProjectIdentity = serde_json::from_slice(&read_bounded(&external)?)?;
            ensure!(
                identity.project_id == other.project_id,
                "Archive folder belongs to another project"
            );
        } else {
            atomic_json(&external, &identity)?;
        }
        Ok(())
    }

    /// Keep this guard alive across load + mutation + index publication.
    pub fn lock(project: &Path) -> Result<File> {
        Self::init_dir(project)?;
        lock_dir(&Self::snapshots_dir(project)?)
    }

    pub fn load(project: &Path) -> Result<Self> {
        if !ProjectIdentity::path(project).exists() {
            return Ok(Self::default());
        }
        let identity = ProjectIdentity::load(project)?;
        Self::load_dir(
            &Self::snapshots_dir(project)?,
            Some(&identity.project_id),
            false,
        )
    }

    pub fn rescan(project: &Path) -> Result<Self> {
        let _lock = Self::lock(project)?;
        let identity = ProjectIdentity::load(project)?;
        let dir = Self::snapshots_dir(project)?;
        let store = Self::load_dir(&dir, Some(&identity.project_id), true)?;
        atomic_json(&dir.join("index.json"), &store)?;
        Ok(store)
    }

    /// Normal reads use the cache. Missing/malformed caches fall back to manifests.
    pub fn load_dir(dir: &Path, project_id: Option<&str>, rescan: bool) -> Result<Self> {
        let external_identity = if dir.join("project.json").exists() {
            let identity: ProjectIdentity =
                serde_json::from_slice(&read_bounded(&dir.join("project.json"))?)?;
            Uuid::parse_str(&identity.project_id)?;
            Some(identity)
        } else {
            None
        };
        if let (Some(expected), Some(identity)) = (project_id, &external_identity) {
            ensure!(
                expected == identity.project_id,
                "Archive directory belongs to another project"
            );
        }
        let project_id =
            project_id.or_else(|| external_identity.as_ref().map(|p| p.project_id.as_str()));
        if !rescan {
            if let Ok(bytes) = read_bounded(&dir.join("index.json")) {
                if bytes.len() as u64 <= MAX_MANIFEST_BYTES {
                    if let Ok(store) = serde_json::from_slice::<Self>(&bytes) {
                        if project_id.is_none_or(|id| id == store.project_id)
                            && store.snapshots.iter().all(|s| {
                                safe_component(&s.archive_name).is_ok()
                                    && s.archive_name.ends_with(".zip")
                            })
                        {
                            return Ok(store);
                        }
                    }
                }
            }
        }
        let mut store = Self {
            project_id: project_id.unwrap_or_default().to_string(),
            ..Self::default()
        };
        if !dir.exists() {
            return Ok(store);
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.path().extension().and_then(|s| s.to_str()) != Some("zip") {
                continue;
            }
            let path = entry.path();
            if !entry.file_type()?.is_file() {
                store
                    .warnings
                    .push(format!("{}: ZIP must be a regular file", path.display()));
                continue;
            }
            let result = read_manifest(&path).and_then(|(manifest, digest)| {
                if store.project_id.is_empty() {
                    store.project_id = manifest.project_id.clone();
                }
                ensure!(
                    manifest.project_id == store.project_id,
                    "ZIP belongs to another project"
                );
                ensure!(
                    !store.snapshots.iter().any(|s| s.id == manifest.version),
                    "Duplicate version ID"
                );
                Ok(snapshot_from_manifest(
                    &manifest,
                    entry.file_name().to_string_lossy().to_string(),
                    digest,
                ))
            });
            match result {
                Ok(snapshot) => store.snapshots.push(snapshot),
                Err(e) => store.warnings.push(format!("{}: {e}", path.display())),
            }
        }
        store
            .snapshots
            .sort_by(|a, b| a.timestamp.cmp(&b.timestamp).then(a.id.cmp(&b.id)));
        for (i, snapshot) in store.snapshots.iter_mut().enumerate() {
            snapshot.number = i + 1;
        }
        Ok(store)
    }

    pub fn save(&self, project: &Path) -> Result<()> {
        atomic_json(&Self::versions_file(project)?, self)
    }

    pub fn find_by_id(&self, id: &str) -> Option<&Snapshot> {
        self.snapshots.iter().find(|s| s.id == id)
    }

    pub fn resolve(&self, id: &str) -> Result<&Snapshot> {
        if let Some(snapshot) = self.find_by_id(id) {
            return Ok(snapshot);
        }
        let matches: Vec<_> = self
            .snapshots
            .iter()
            .filter(|s| s.id.starts_with(id))
            .collect();
        ensure!(matches.len() == 1, "Version '{id}' not found or ambiguous");
        Ok(matches[0])
    }

    pub fn collect_packable_files(
        project: &Path,
        ui: &vibe_core::ui::CliUi,
    ) -> Result<Vec<PathBuf>> {
        let rules = vibe_core::ignore::IgnoreRules::load_from_project(project);
        let mut files = Vec::new();
        ui.run_with_spinner("Scanning files...", "status", || -> Result<()> {
            for entry in walkdir::WalkDir::new(project)
                .into_iter()
                .filter_entry(|e| {
                    let rel = e.path().strip_prefix(project).unwrap();
                    !rel.components().any(|c| {
                        c.as_os_str().to_str().is_some_and(|s| {
                            s.eq_ignore_ascii_case(".git") || s.eq_ignore_ascii_case(".v-cli")
                        })
                    }) && !rules.is_ignored(rel)
                })
            {
                let entry = entry?;
                let rel = entry.path().strip_prefix(project)?;
                if rules.is_ignored(rel) {
                    continue;
                }
                ensure!(
                    !entry.file_type().is_symlink(),
                    "Symbolic links are not supported in snapshots: {}",
                    rel.display()
                );
                if entry.file_type().is_file() {
                    files.push(entry.path().to_path_buf());
                }
            }
            Ok(())
        })?;
        ensure!(
            !files.is_empty(),
            "No files found to snapshot (all ignored?)"
        );
        files.sort();
        Ok(files)
    }

    pub async fn create_snapshot_from_files(
        &mut self,
        project: &Path,
        id: &str,
        description: Option<String>,
        files: Vec<PathBuf>,
        version_update: &crate::version_file::VersionUpdate,
        ui: &vibe_core::ui::CliUi,
    ) -> Result<Snapshot> {
        ensure!(
            !id.trim().is_empty() && id.len() <= 200 && !id.chars().any(char::is_control),
            "Version ID must contain 1..200 bytes"
        );
        ensure!(
            self.find_by_id(id).is_none(),
            "Version id '{id}' already exists"
        );
        let config: crate::config::VvConfig = vibe_core::config::ConfigManager::new("vv")
            .load_merged(Some(project))?
            .unwrap_or_default();
        ensure!(
            !files.is_empty()
                && files.len()
                    <= config
                        .max_files_per_snapshot
                        .unwrap_or(MAX_FILES)
                        .min(MAX_FILES),
            "Invalid snapshot file count"
        );
        version_update.ensure_unchanged()?;
        let identity = ProjectIdentity::load(project)?;
        let dir = Self::snapshots_dir(project)?;
        let timestamp = Utc::now();
        let archive_name = format!(
            "{}--{}--{}.zip",
            timestamp.format("%Y%m%dT%H%M%S"),
            crate::backup::sanitize_for_filename(id),
            Uuid::new_v4()
        );
        let mut temporary = tempfile::NamedTempFile::new_in(&dir)?;
        let mut zip = zip::ZipWriter::new(temporary.as_file_mut());
        let mut hashes = BTreeMap::new();
        let mut sizes = BTreeMap::new();
        let mut executable_files = Vec::new();
        let mut total_size_bytes = 0u64;
        for source in files {
            let relative = source
                .strip_prefix(project)?
                .components()
                .map(|c| {
                    c.as_os_str()
                        .to_str()
                        .context("Non-UTF8 filenames are not supported")
                })
                .collect::<Result<Vec<_>>>()?
                .join("/");
            safe_project_file(&relative)?;
            let projected = version_update.content_for(&source);
            let before = if projected.is_some() {
                None
            } else {
                let resolved = dunce::canonicalize(&source)?;
                ensure!(
                    resolved.starts_with(dunce::canonicalize(project)?),
                    "Source escaped project"
                );
                let metadata = fs::symlink_metadata(&source)?;
                ensure!(
                    metadata.is_file() && !metadata.file_type().is_symlink(),
                    "Source is not a regular file"
                );
                Some(metadata)
            };
            let expected_size = projected
                .map(|bytes| bytes.len() as u64)
                .unwrap_or_else(|| before.as_ref().unwrap().len());
            total_size_bytes = total_size_bytes
                .checked_add(expected_size)
                .context("Snapshot size overflow")?;
            ensure!(
                total_size_bytes <= MAX_TOTAL_BYTES,
                "Snapshot exceeds 100 GiB limit"
            );
            let executable = if projected.is_some() {
                version_update.is_executable()
            } else {
                before.as_ref().is_some_and(is_executable)
            };
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .unix_permissions(if executable { 0o755 } else { 0o644 });
            zip.start_file(format!("files/{relative}"), options)?;
            let (size, hash) = if let Some(bytes) = projected {
                copy_hashed(&mut std::io::Cursor::new(bytes), &mut zip, expected_size)?
            } else {
                let before = before.as_ref().unwrap();
                let mut input = File::open(&source)?;
                let result = copy_hashed(&mut input, &mut zip, expected_size)?;
                let after = input.metadata()?;
                ensure!(
                    result.0 == before.len()
                        && before.modified()? == after.modified()?
                        && before.len() == after.len(),
                    "File changed while saving: {relative}"
                );
                result
            };
            if executable {
                executable_files.push(relative.clone());
            }
            ensure!(
                hashes.insert(relative.clone(), hash).is_none(),
                "Duplicate archive path"
            );
            sizes.insert(relative, size);
        }
        let description = if description.is_some() {
            description
        } else {
            let previous_manifest = self.snapshots.last().and_then(|s| {
                Self::archive_path(project, s)
                    .and_then(|path| read_manifest(&path))
                    .map(|(m, _)| m)
                    .ok()
            });
            let previous = previous_manifest.as_ref().map(|m| &m.file_hashes);
            let added: Vec<_> = hashes
                .keys()
                .filter(|p| previous.is_none_or(|old| !old.contains_key(*p)))
                .cloned()
                .collect();
            let modified: Vec<_> = hashes
                .iter()
                .filter(|(p, h)| {
                    previous
                        .and_then(|old| old.get(*p))
                        .is_some_and(|old| old != *h)
                })
                .map(|(p, _)| p.clone())
                .collect();
            let deleted: Vec<_> = previous
                .into_iter()
                .flat_map(|old| old.keys())
                .filter(|p| !hashes.contains_key(*p))
                .cloned()
                .collect();
            Some(
                crate::ai::generate_description(project, &added, &modified, &deleted)
                    .await
                    .unwrap_or_else(|| {
                        format!(
                            "Added: {}, Modified: {}, Deleted: {}",
                            added.len(),
                            modified.len(),
                            deleted.len()
                        )
                    }),
            )
        };
        let manifest = SnapshotManifest {
            schema_version: 2,
            state: "complete".into(),
            project_id: identity.project_id,
            project: identity.name,
            version: id.into(),
            description,
            timestamp,
            file_count: hashes.len(),
            total_size_bytes,
            files_root: SNAPSHOT_FILES_DIR.into(),
            file_hashes: hashes,
            file_sizes: sizes,
            executable_files,
        };
        let bytes = serde_json::to_vec_pretty(&manifest)?;
        ensure!(
            bytes.len() as u64 <= MAX_MANIFEST_BYTES,
            "Manifest is too large"
        );
        zip.start_file(
            SNAPSHOT_MANIFEST,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )?;
        zip.write_all(&bytes)?;
        zip.finish()?;
        temporary.as_file().sync_all()?;
        // Verify before publishing. An interrupted index update never destroys the ZIP.
        verify_archive(temporary.path(), None)?;
        let destination = dir.join(&archive_name);
        version_update.ensure_unchanged()?;
        temporary.persist_noclobber(&destination)?;
        let mut snapshot =
            snapshot_from_manifest(&manifest, archive_name, hex::encode(Sha256::digest(&bytes)));
        snapshot.number = self.snapshots.len() + 1;
        self.project_id = manifest.project_id;
        self.snapshots.push(snapshot.clone());
        atomic_json(&dir.join("index.json"), self)
            .context("ZIP saved, but index update failed; run `vv list --rescan`")?;
        ui.success(&format!("ZIP saved: {}", destination.display()));
        version_update.publish().with_context(|| format!(
            "ZIP and index saved at {}, but VERSION update failed. The archive is valid; do not blindly repeat save. Update VERSION to {id} after resolving the conflict.", destination.display()))?;
        ui.success(&format!("VERSION updated: {id}"));
        Ok(snapshot)
    }
}

fn snapshot_from_manifest(
    m: &SnapshotManifest,
    archive_name: String,
    manifest_digest: String,
) -> Snapshot {
    Snapshot {
        id: m.version.clone(),
        number: 0,
        description: m.description.clone(),
        timestamp: m.timestamp,
        file_count: m.file_count,
        archive_name,
        total_size_bytes: m.total_size_bytes,
        manifest_digest,
    }
}

pub fn read_manifest(path: &Path) -> Result<(SnapshotManifest, String)> {
    let mut archive = zip::ZipArchive::new(File::open(path)?)?;
    ensure!(archive.len() <= MAX_FILES + 1, "Too many ZIP entries");
    let entry = archive.by_name(SNAPSHOT_MANIFEST)?;
    ensure!(
        entry.is_file()
            && entry
                .unix_mode()
                .is_none_or(|mode| mode & 0o170000 == 0 || mode & 0o170000 == 0o100000),
        "Manifest must be a regular ZIP file"
    );
    ensure!(
        entry.size() <= MAX_MANIFEST_BYTES,
        "Manifest exceeds safe read limit"
    );
    let mut bytes = Vec::new();
    entry.take(MAX_MANIFEST_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_MANIFEST_BYTES,
        "Manifest exceeds safe read limit"
    );
    let manifest: SnapshotManifest = serde_json::from_slice(&bytes)?;
    ensure!(
        manifest.schema_version == 2
            && manifest.state == "complete"
            && manifest.files_root == "files",
        "Unsupported or incomplete archive format"
    );
    Uuid::parse_str(&manifest.project_id)?;
    ensure!(
        !manifest.version.trim().is_empty()
            && manifest.version.len() <= 200
            && !manifest.version.chars().any(char::is_control),
        "Invalid version ID"
    );
    ensure!(
        manifest.file_count <= MAX_FILES
            && manifest.file_count == manifest.file_hashes.len()
            && manifest.file_sizes.len() == manifest.file_count,
        "Invalid manifest file count"
    );
    let mut total = 0u64;
    let mut paths = HashSet::new();
    for (path, hash) in &manifest.file_hashes {
        safe_project_file(path)?;
        // Portable archives cannot contain case-colliding paths or file/parent collisions.
        ensure!(
            paths.insert(path.to_lowercase()),
            "Case-colliding archive paths"
        );
        ensure!(
            hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid SHA-256"
        );
        total = total
            .checked_add(*manifest.file_sizes.get(path).context("Missing file size")?)
            .context("Size overflow")?;
    }
    for path in &paths {
        let mut parent = Path::new(path).parent();
        while let Some(p) = parent {
            ensure!(
                !paths.contains(&p.to_string_lossy().to_string()),
                "Conflicting file and directory paths"
            );
            parent = p.parent();
        }
    }
    ensure!(
        total == manifest.total_size_bytes && total <= MAX_TOTAL_BYTES,
        "Invalid archive size"
    );
    ensure!(
        manifest
            .executable_files
            .iter()
            .all(|p| manifest.file_hashes.contains_key(p)),
        "Invalid executable path"
    );
    Ok((manifest, hex::encode(Sha256::digest(&bytes))))
}

/// Verify every entry; optionally extract into a NEW private staging directory.
pub fn verify_archive(path: &Path, output: Option<&Path>) -> Result<SnapshotManifest> {
    let (manifest, _) = read_manifest(path)?;
    let mut archive = zip::ZipArchive::new(File::open(path)?)?;
    ensure!(
        archive.len() == manifest.file_count + 1,
        "Unexpected ZIP entry count"
    );
    let mut seen = HashSet::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        ensure!(seen.insert(name.clone()), "Duplicate ZIP entry");
        if name == SNAPSHOT_MANIFEST {
            continue;
        }
        let relative = name
            .strip_prefix("files/")
            .context("Unexpected ZIP entry")?;
        safe_project_file(relative)?;
        let expected = manifest
            .file_hashes
            .get(relative)
            .context("Unlisted ZIP entry")?;
        let size = manifest.file_sizes[relative];
        if let Some(mode) = entry.unix_mode() {
            ensure!(
                mode & 0o170000 == 0 || mode & 0o170000 == 0o100000,
                "ZIP links and special files are not supported"
            );
        }
        ensure!(
            entry.is_file() && entry.size() == size,
            "Invalid ZIP file size/type"
        );
        let (written, hash) = if let Some(root) = output {
            let target = root.join(relative);
            fs::create_dir_all(target.parent().unwrap())?;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)?;
            let result = copy_hashed(&mut entry, &mut file, size)?;
            set_executable(
                &target,
                manifest.executable_files.iter().any(|p| p == relative),
            )?;
            result
        } else {
            copy_hashed(&mut entry, &mut std::io::sink(), size)?
        };
        ensure!(
            written == size && &hash == expected,
            "Integrity check failed: {relative}"
        );
    }
    Ok(manifest)
}

/// Restore only into a new or empty directory. Never overwrite, clean, or run archive hooks.
pub fn restore_archive(archive: &Path, target: &Path) -> Result<SnapshotManifest> {
    let archive = dunce::canonicalize(archive)?;
    let raw_target = if target.is_absolute() {
        target.to_path_buf()
    } else {
        std::env::current_dir()?.join(target)
    };
    for ancestor in raw_target.ancestors() {
        if let Ok(meta) = fs::symlink_metadata(ancestor) {
            ensure!(
                !meta.file_type().is_symlink(),
                "Restore target/parents must not be symlinks"
            );
        }
    }
    let target = absolute_path(&raw_target)?;
    ensure!(
        target.parent().is_some(),
        "Cannot restore to filesystem root"
    );
    if target.exists() {
        ensure!(fs::symlink_metadata(&target)?.is_dir() && fs::read_dir(&target)?.next().is_none(), "Restore target must be a new or empty directory; existing files will not be overwritten");
    }
    let parent = target.parent().unwrap();
    fs::create_dir_all(parent)?;
    let stage = tempfile::Builder::new()
        .prefix(".vv-restore-")
        .tempdir_in(parent)?;
    let manifest = verify_archive(&archive, Some(stage.path()))?;
    // Recheck after verification. Never remove an existing file or nonempty directory.
    if target.exists() {
        ensure!(
            fs::symlink_metadata(&target)?.is_dir(),
            "Target is not a regular directory"
        );
        fs::remove_dir(&target).context("Target became non-empty during restore")?;
    }
    fs::rename(stage.path(), &target)?;
    Ok(manifest)
}

pub fn absolute_path(path: &Path) -> Result<PathBuf> {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut resolved = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                ensure!(resolved.pop(), "Invalid path");
            }
            other => resolved.push(other.as_os_str()),
        }
    }
    // Resolve existing ancestors too, including symlinked archive roots.
    let mut ancestor = resolved.as_path();
    let mut suffix = Vec::new();
    while !ancestor.exists() {
        suffix.push(ancestor.file_name().context("Invalid path")?.to_os_string());
        ancestor = ancestor.parent().context("Invalid path")?;
    }
    let mut absolute = dunce::canonicalize(ancestor)?;
    for part in suffix.into_iter().rev() {
        absolute.push(part);
    }
    Ok(absolute)
}

pub(crate) fn read_bounded(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_MANIFEST_BYTES,
        "Metadata exceeds 16 MiB limit"
    );
    Ok(bytes)
}

fn safe_project_file(value: &str) -> Result<()> {
    safe_relative(value)?;
    ensure!(
        !value
            .split('/')
            .any(|p| p.eq_ignore_ascii_case(".git") || p.eq_ignore_ascii_case(".v-cli")),
        "VCS and vv metadata must not be archived/restored"
    );
    Ok(())
}

fn safe_component(value: &str) -> Result<()> {
    safe_relative(value)?;
    ensure!(!value.contains('/'), "Expected a filename, not a path");
    Ok(())
}

fn safe_relative(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && !value.chars().any(char::is_control)
            && !value.contains(['\\', ':', '\0', '<', '>', '"', '|', '?', '*'])
            && !value.starts_with('/'),
        "Unsafe archive path"
    );
    for part in value.split('/') {
        ensure!(
            !part.is_empty() && part != "." && part != ".." && !part.ends_with(['.', ' ']),
            "Unsafe archive path"
        );
        let base = part.split('.').next().unwrap().to_ascii_uppercase();
        ensure!(
            !matches!(
                base.as_str(),
                "CON"
                    | "PRN"
                    | "AUX"
                    | "NUL"
                    | "COM1"
                    | "COM2"
                    | "COM3"
                    | "COM4"
                    | "COM5"
                    | "COM6"
                    | "COM7"
                    | "COM8"
                    | "COM9"
                    | "LPT1"
                    | "LPT2"
                    | "LPT3"
                    | "LPT4"
                    | "LPT5"
                    | "LPT6"
                    | "LPT7"
                    | "LPT8"
                    | "LPT9"
            ),
            "Non-portable archive path"
        );
    }
    Ok(())
}

fn copy_hashed(
    input: &mut impl Read,
    output: &mut impl Write,
    limit: u64,
) -> Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        total = total.checked_add(read as u64).context("Size overflow")?;
        ensure!(total <= limit, "File exceeds declared size");
        hasher.update(&buffer[..read]);
        output.write_all(&buffer[..read])?;
    }
    Ok((total, hex::encode(hasher.finalize())))
}

pub fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("No parent")?)?;
    temp.write_all(&serde_json::to_vec_pretty(value)?)?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
}

pub fn lock_dir(dir: &Path) -> Result<File> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(".lock"))?;
    file.try_lock_exclusive()
        .context("Archive store is busy; retry after the other vv operation finishes")?;
    Ok(file)
}

fn is_executable(metadata: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        false
    }
}
fn set_executable(path: &Path, executable: bool) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            path,
            fs::Permissions::from_mode(if executable { 0o755 } else { 0o644 }),
        )?;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, executable);
    }
    Ok(())
}
