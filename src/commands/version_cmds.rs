//! Version queries and explicit local archive deletion/recovery.
use crate::backup::{self, BackupConfig};
use crate::snapshot::{self, ProjectIdentity, SnapshotStore};
use anyhow::{ensure, Context, Result};
use std::{env, path::PathBuf};
use vibe_core::ui::CliUi;

pub async fn handle_list(
    ui: &CliUi,
    limit: i32,
    search: Option<String>,
    since: Option<String>,
    until: Option<String>,
    rescan: bool,
    store_dir: Option<PathBuf>,
) -> Result<()> {
    let project = env::current_dir()?;
    let (store, dir) = if let Some(dir) = store_dir {
        let store = if rescan {
            let _lock = snapshot::lock_dir(&dir)?;
            let store = SnapshotStore::load_dir(&dir, None, true)?;
            snapshot::atomic_json(&dir.join("index.json"), &store)?;
            store
        } else {
            SnapshotStore::load_dir(&dir, None, false)?
        };
        (store, dir)
    } else {
        let store = if rescan {
            SnapshotStore::rescan(&project)?
        } else {
            SnapshotStore::load(&project)?
        };
        let dir = if ProjectIdentity::path(&project).exists() {
            SnapshotStore::snapshots_dir(&project)?
        } else {
            PathBuf::new()
        };
        (store, dir)
    };
    for warning in &store.warnings {
        ui.warn(warning);
    }
    let since = since
        .map(|s| parse_filter_date(&s).context("Invalid --since date"))
        .transpose()?;
    let until = until
        .map(|s| parse_filter_date(&s).context("Invalid --until date"))
        .transpose()?;
    let search = search.map(|s| s.to_lowercase());
    let filtered: Vec<_> = store
        .snapshots
        .iter()
        .rev()
        .filter(|s| {
            search.as_ref().is_none_or(|q| {
                format!("{} {}", s.id, s.description.as_deref().unwrap_or(""))
                    .to_lowercase()
                    .contains(q)
            }) && since.is_none_or(|d| s.timestamp.date_naive() >= d)
                && until.is_none_or(|d| s.timestamp.date_naive() <= d)
        })
        .collect();
    let rows: Vec<_> = filtered
        .iter()
        .take(if limit <= 0 {
            usize::MAX
        } else {
            limit as usize
        })
        .map(|s| {
            vec![
                s.id.clone(),
                s.timestamp.format("%Y-%m-%d %H:%M").to_string(),
                format!(
                    "{} files, {}",
                    s.file_count,
                    backup::format_size(s.total_size_bytes)
                ),
                if dir.join(&s.archive_name).is_file() {
                    "present (not verified)".into()
                } else {
                    "MISSING".into()
                },
                s.description.clone().unwrap_or_default(),
            ]
        })
        .collect();
    ui.table(
        "Version History",
        &["ID", "DATE", "STATS", "ARCHIVE", "DESCRIPTION"],
        &rows,
        "list",
    );
    ui.info(&format!(
        "{} matching (total: {})",
        filtered.len(),
        store.snapshots.len()
    ));
    ui.info("Listing reads metadata only. Use --rescan to discover copied ZIPs; restoration verifies contents.");
    Ok(())
}

/// Enumerate the external library, even if the original projects no longer exist.
pub async fn handle_projects(ui: &CliUi) -> Result<()> {
    let root = backup::resolve_local_backup_root(&BackupConfig::load(&env::current_dir()?)?);
    ui.info(&format!("Archive root: {}", root.display()));
    let mut rows = Vec::new();
    if root.is_dir() {
        for entry in std::fs::read_dir(&root)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let dir = entry.path();
            match snapshot::read_bounded(&dir.join("project.json")).ok().and_then(|b| serde_json::from_slice::<ProjectIdentity>(&b).ok()) {
                Some(p) => rows.push(vec![p.name, p.project_id, dir.display().to_string()]),
                None => ui.warn(&format!("Unrecognized project directory: {} (use `vv list --store <directory> --rescan`)", dir.display())),
            }
        }
    }
    rows.sort();
    ui.table(
        "Archived Projects",
        &["PROJECT", "ID", "STORE"],
        &rows,
        "list",
    );
    Ok(())
}

pub async fn handle_restore(
    ui: &CliUi,
    version_id: Option<String>,
    archive: Option<PathBuf>,
    target_dir: Option<String>,
) -> Result<()> {
    let project = env::current_dir()?;
    let archive = if let Some(archive) = archive {
        archive
    } else {
        let store = SnapshotStore::load(&project)?;
        let version = version_id.context("Specify a version ID or --archive <zip>")?;
        SnapshotStore::archive_path(&project, store.resolve(&version)?)?
    };
    let (manifest, _) = snapshot::read_manifest(&archive)?;
    let target = target_dir.map(PathBuf::from).unwrap_or_else(|| {
        project.parent().unwrap_or(&project).join(format!(
            "{}_restored_{}",
            backup::sanitize_for_filename(&manifest.project),
            backup::sanitize_for_filename(&manifest.version)
        ))
    });
    ui.info(&format!(
        "Archive: {}\nRestore to: {}",
        archive.display(),
        target.display()
    ));
    let manifest = snapshot::restore_archive(&archive, &target)?;
    ui.success(&format!(
        "Restored {} ({} files) to {}",
        manifest.version,
        manifest.file_count,
        target.display()
    ));
    ui.info("Archive hooks were not executed. Git history and ignored files are not included.");
    Ok(())
}

pub async fn handle_status(ui: &CliUi) -> Result<()> {
    let project = env::current_dir()?;
    if !ProjectIdentity::path(&project).exists() {
        ui.warn("Project not initialized. Run `vv init`.");
        return Ok(());
    }
    let store = SnapshotStore::load(&project)?;
    let dir = SnapshotStore::snapshots_dir(&project)?;
    let identity = ProjectIdentity::load(&project)?;
    let mut total = 0;
    let mut missing = 0;
    for s in &store.snapshots {
        match std::fs::metadata(dir.join(&s.archive_name)) {
            Ok(m) => total += m.len(),
            Err(_) => missing += 1,
        }
    }
    let config = BackupConfig::load(&project)?;
    ui.key_values(
        &identity.name,
        &[
            ("Project ID", identity.project_id),
            ("Versions", store.snapshots.len().to_string()),
            ("Missing ZIPs", missing.to_string()),
            ("Archive Disk", backup::format_size(total)),
            ("Archive Store", dir.display().to_string()),
            (
                "Latest Version",
                store
                    .snapshots
                    .last()
                    .map(|s| s.id.clone())
                    .unwrap_or_default(),
            ),
            (
                "Cloud Sync Folder",
                config.cloud_path.unwrap_or_else(|| "Not configured".into()),
            ),
        ],
        "status",
    );
    Ok(())
}

pub async fn handle_delete(ui: &CliUi, version_id: &str, yes: bool) -> Result<()> {
    let project = env::current_dir()?;
    let _lock = SnapshotStore::lock(&project)?;
    let mut store = SnapshotStore::load(&project)?;
    let id = store.resolve(version_id)?.id.clone();
    let index = store.snapshots.iter().position(|s| s.id == id).unwrap();
    let archive = SnapshotStore::archive_path(&project, &store.snapshots[index])?;
    if !yes
        && !dialoguer::Confirm::new()
            .with_prompt(format!(
                "Delete local ZIP for {id}? Cloud copies are NOT deleted."
            ))
            .default(false)
            .interact()?
    {
        return Ok(());
    }
    match std::fs::remove_file(archive) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    store.snapshots.remove(index);
    store.save(&project)?;
    ui.success(&format!("Deleted {id} locally; cloud copies unchanged."));
    Ok(())
}

pub async fn handle_clean(
    ui: &CliUi,
    keep: Option<i32>,
    before: Option<String>,
    yes: bool,
) -> Result<()> {
    ensure!(
        keep.is_some() ^ before.is_some(),
        "Specify exactly one of --keep or --before"
    );
    let project = env::current_dir()?;
    let _lock = SnapshotStore::lock(&project)?;
    let mut store = SnapshotStore::load(&project)?;
    let count = if let Some(keep) = keep {
        ensure!(keep >= 0, "--keep cannot be negative");
        store.snapshots.len().saturating_sub(keep as usize)
    } else {
        let date =
            parse_filter_date(before.as_deref().unwrap()).context("Invalid --before date")?;
        store
            .snapshots
            .iter()
            .take_while(|s| s.timestamp.date_naive() < date)
            .count()
    };
    if count == 0 {
        ui.info("Nothing to clean.");
        return Ok(());
    }
    if !yes
        && !dialoguer::Confirm::new()
            .with_prompt(format!(
                "Delete {count} local ZIPs? Cloud copies are NOT deleted."
            ))
            .default(false)
            .interact()?
    {
        return Ok(());
    }
    for snapshot in &store.snapshots[..count] {
        match std::fs::remove_file(SnapshotStore::archive_path(&project, snapshot)?) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    store.snapshots.drain(..count);
    store.save(&project)?;
    ui.success(&format!(
        "Deleted {count} local versions; cloud copies unchanged."
    ));
    Ok(())
}

pub async fn handle_show(ui: &CliUi, version: &str) -> Result<()> {
    let project = env::current_dir()?;
    let store = SnapshotStore::load(&project)?;
    let s = store.resolve(version)?;
    ui.key_values_str(
        "Snapshot",
        &[
            ("ID", &s.id),
            ("Date", &s.timestamp.to_string()),
            ("Description", s.description.as_deref().unwrap_or("")),
            ("Files", &s.file_count.to_string()),
            (
                "ZIP",
                &SnapshotStore::archive_path(&project, s)?
                    .display()
                    .to_string(),
            ),
            ("Manifest SHA-256", &s.manifest_digest),
            (
                "Uncompressed Size",
                &backup::format_size(s.total_size_bytes),
            ),
        ],
    );
    Ok(())
}

pub async fn handle_diff(ui: &CliUi, from: Option<String>, to: Option<String>) -> Result<()> {
    let project = env::current_dir()?;
    let store = SnapshotStore::load(&project)?;
    let (a, b) = match (from, to) {
        (Some(a), Some(b)) => (store.resolve(&a)?, store.resolve(&b)?),
        (None, None) => {
            ensure!(store.snapshots.len() >= 2, "Need at least two versions");
            let n = store.snapshots.len();
            (&store.snapshots[n - 2], &store.snapshots[n - 1])
        }
        _ => anyhow::bail!("Provide both versions or neither"),
    };
    let (left, _) = snapshot::read_manifest(&SnapshotStore::archive_path(&project, a)?)?;
    let (right, _) = snapshot::read_manifest(&SnapshotStore::archive_path(&project, b)?)?;
    let mut rows = Vec::new();
    for (path, hash) in &right.file_hashes {
        match left.file_hashes.get(path) {
            None => rows.push(vec!["Added".into(), path.clone()]),
            Some(old) if old != hash => rows.push(vec!["Modified".into(), path.clone()]),
            _ => {}
        }
    }
    for path in left
        .file_hashes
        .keys()
        .filter(|p| !right.file_hashes.contains_key(*p))
    {
        rows.push(vec!["Removed".into(), path.clone()]);
    }
    ui.info(&format!("Comparing {} -> {}", a.id, b.id));
    ui.table("File Changes", &["STATUS", "FILE"], &rows, "diff");
    Ok(())
}

fn parse_filter_date(raw: &str) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .ok()
        .or_else(|| chrono::NaiveDate::parse_from_str(&format!("{raw}-01"), "%Y-%m-%d").ok())
}
