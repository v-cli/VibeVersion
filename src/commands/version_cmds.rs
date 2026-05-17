//! Version management commands: list, restore, status, delete, clean, show, diff.

use crate::backup::{self, BackupConfig};
use crate::snapshot::SnapshotStore;
use anyhow::Result;
use std::env;
use vibe_core::ui::CliUi;

/// List recorded version snapshots with filtering.
pub async fn handle_list(
    ui: &CliUi,
    limit: i32,
    search: Option<String>,
    since: Option<String>,
    until: Option<String>,
) -> Result<()> {
    ui.section("Version History", "📚");
    let current_dir = env::current_dir()?;
    let store = SnapshotStore::load(&current_dir)?;

    if store.snapshots.is_empty() {
        ui.info("No snapshots found. Run `vv save` to create your first version.");
        return Ok(());
    }

    let search_lower = search.map(|s| s.to_lowercase());
    let since_date = since.and_then(|s| parse_filter_date(&s));
    let until_date = until.and_then(|s| parse_filter_date(&s));

    let filtered: Vec<_> = store
        .snapshots
        .iter()
        .filter(|snap| {
            if let Some(ref s) = search_lower {
                let haystack = format!("{} {}", snap.id, snap.description.as_deref().unwrap_or(""))
                    .to_lowercase();
                if !haystack.contains(s) {
                    return false;
                }
            }
            if let Some(ref sd) = since_date {
                if snap.timestamp.date_naive() < *sd {
                    return false;
                }
            }
            if let Some(ref ud) = until_date {
                if snap.timestamp.date_naive() > *ud {
                    return false;
                }
            }
            true
        })
        .collect();

    if filtered.is_empty() {
        ui.info("No matching versions found.");
        return Ok(());
    }

    let mut rows = Vec::new();
    let iter: Box<dyn Iterator<Item = &&crate::snapshot::Snapshot>> = if limit <= 0 {
        Box::new(filtered.iter().rev())
    } else {
        Box::new(filtered.iter().rev().take(limit as usize))
    };

    for snap in iter {
        let msg = snap.description.as_deref().unwrap_or("-");
        let date = snap.timestamp.format("%Y-%m-%d %H:%M").to_string();
        let stats = format!(
            "{} files, {}",
            snap.file_count,
            backup::format_size(snap.zip_size_bytes)
        );
        rows.push(vec![snap.id.clone(), date, stats, msg.to_string()]);
    }

    // Print table directly without extra section header
    let columns = &["ID", "DATE", "STATS", "DESCRIPTION"];
    let mut widths: Vec<usize> = columns.iter().map(|c| c.len()).collect();
    for row in &rows {
        for (i, cell) in row.iter().enumerate() {
            if i < widths.len() {
                widths[i] = widths[i].max(cell.len());
            }
        }
    }

    let header: String = columns
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{:width$}", c, width = widths[i]))
        .collect::<Vec<_>>()
        .join(" | ");
    let divider: String = widths
        .iter()
        .map(|w| "-".repeat(*w))
        .collect::<Vec<_>>()
        .join("-+-");

    println!("  {}", header);
    println!("  {}", divider);

    for row in &rows {
        let rendered: String = columns
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let value = row.get(i).cloned().unwrap_or_default();
                format!("{:width$}", value, width = widths[i])
            })
            .collect::<Vec<_>>()
            .join(" | ");
        println!("  {}", rendered);
    }
    println!();

    ui.info(&format!(
        "{} matching (total: {})",
        filtered.len(),
        store.snapshots.len()
    ));
    Ok(())
}

/// Restore files from a specific version.
pub async fn handle_restore(
    ui: &CliUi,
    version_id: &str,
    target_dir: Option<String>,
    clean: bool,
) -> Result<()> {
    ui.section("Restore", "📦");
    let current_dir = env::current_dir()?;
    let store = SnapshotStore::load(&current_dir)?;

    let snap = store
        .find_by_id(version_id)
        .or_else(|| {
            store
                .snapshots
                .iter()
                .find(|s| s.id.starts_with(version_id))
        })
        .ok_or_else(|| anyhow::anyhow!("Version '{}' not found", version_id))?;

    let zip_path = SnapshotStore::snapshots_dir(&current_dir).join(&snap.zip_name);
    if !zip_path.exists() {
        ui.error(&format!("Snapshot file not found: {}", zip_path.display()));
        return Ok(());
    }

    // Determine restore target
    let restore_to = if let Some(ref dir) = target_dir {
        std::path::PathBuf::from(dir)
    } else {
        let safe_name = backup::sanitize_for_filename(
            &current_dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy(),
        );
        let safe_id = backup::sanitize_for_filename(&snap.id);
        current_dir
            .parent()
            .unwrap_or(&current_dir)
            .join(format!("{}_restored_{}", safe_name, safe_id))
    };

    // Check if restoring into current project
    let restoring_into_project =
        dunce::canonicalize(&restore_to).ok() == dunce::canonicalize(&current_dir).ok();
    if restoring_into_project {
        ui.warn("WARNING: About to overwrite files in the current project directory!");
        if clean {
            ui.error("Cannot use --clean when restoring into the current project directory.");
            return Ok(());
        }
        if !dialoguer::Confirm::new()
            .with_prompt("Continue?")
            .default(false)
            .interact()?
        {
            ui.info("Cancelled.");
            return Ok(());
        }
    }

    std::fs::create_dir_all(&restore_to)?;

    // Clean if requested
    if clean && !restoring_into_project && restore_to.exists() {
        for entry in std::fs::read_dir(&restore_to)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                std::fs::remove_dir_all(entry.path())?;
            } else {
                std::fs::remove_file(entry.path())?;
            }
        }
        ui.info("Target directory cleaned.");
    }

    // Extract
    let file = std::fs::File::open(&zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    archive.extract(&restore_to)?;

    ui.success(&format!(
        "Restored {} \"{}\"",
        snap.id,
        snap.description.as_deref().unwrap_or("")
    ));
    ui.info(&format!("Location: {}", restore_to.display()));
    Ok(())
}

/// View current project status.
pub async fn handle_status(ui: &CliUi) -> Result<()> {
    ui.section("Status", "📊");
    let current_dir = env::current_dir()?;
    let project_name = current_dir
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();

    if !SnapshotStore::vv_dir(&current_dir).exists() {
        ui.warn("Project not initialized. Run `vv init` to get started.");
        return Ok(());
    }

    let store = SnapshotStore::load(&current_dir)?;
    let bcfg = BackupConfig::load(&current_dir);
    let local_root = backup::resolve_local_backup_root(&bcfg);
    let cloud_root = backup::get_configured_cloud(&bcfg);

    // Count packable files
    let rules = vibe_core::ignore::IgnoreRules::load_from_project(&current_dir);
    let mut file_count = 0usize;
    for entry in walkdir::WalkDir::new(&current_dir)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if entry.file_type().is_file() {
            let rel = entry.path().strip_prefix(&current_dir).unwrap();
            if !rel.starts_with(".vibe") && !rel.starts_with(".git") && !rules.is_ignored(rel) {
                file_count += 1;
            }
        }
    }

    // Snapshot disk usage
    let snapshots_dir = SnapshotStore::snapshots_dir(&current_dir);
    let mut total_size = 0u64;
    if snapshots_dir.exists() {
        for entry in std::fs::read_dir(&snapshots_dir)? {
            if let Ok(e) = entry {
                if let Ok(meta) = e.metadata() {
                    total_size += meta.len();
                }
            }
        }
    }

    // Latest version info
    let latest_info = if let Some(last) = store.snapshots.last() {
        format!(
            "{}\n{}\n{}",
            last.id,
            last.timestamp.format("%Y-%m-%d %H:%M"),
            last.description.as_deref().unwrap_or("-")
        )
    } else {
        "(none)".to_string()
    };

    // AI status
    let ctx = vibe_core::config::provider::Context {
        cli_provider: None,
        cli_model: None,
        project_config_provider: None,
        project_config_model: None,
        global_config_provider: None,
        global_config_model: None,
    };
    let ai = vibe_core::config::provider::ProfileManager::resolve_ai_settings(&ctx);
    let ai_status = if ai.api_key.is_some() {
        format!("Enabled ({}/{})", ai.provider, ai.model)
    } else {
        "Not configured".to_string()
    };

    ui.key_values(
        &project_name,
        &[
            ("Versions", store.snapshots.len().to_string()),
            (
                "Packable Files",
                format!("{} (excluding ignored)", file_count),
            ),
            ("Snapshot Disk", backup::format_size(total_size)),
            ("Latest Version", latest_info),
            ("Local Backup", local_root.display().to_string()),
            (
                "Cloud Root",
                cloud_root
                    .map(|p| p.display().to_string())
                    .unwrap_or("Not configured".to_string()),
            ),
            ("AI Description", ai_status),
        ],
        "status",
    );
    Ok(())
}

/// Delete a specific version.
pub async fn handle_delete(ui: &CliUi, version_id: &str, yes: bool) -> Result<()> {
    ui.section("Delete", "🗑");
    let current_dir = env::current_dir()?;
    let mut store = SnapshotStore::load(&current_dir)?;

    let idx = store
        .snapshots
        .iter()
        .position(|s| s.id == version_id || s.id.starts_with(version_id))
        .ok_or_else(|| anyhow::anyhow!("Version '{}' not found", version_id))?;

    let snap = &store.snapshots[idx];
    let snap_id = snap.id.clone();
    let zip_name = snap.zip_name.clone();

    if !yes {
        if !dialoguer::Confirm::new()
            .with_prompt(format!("Delete version {} and its snapshot file?", snap_id))
            .default(false)
            .interact()?
        {
            ui.info("Cancelled.");
            return Ok(());
        }
    }

    // Remove zip file
    let zip_path = SnapshotStore::snapshots_dir(&current_dir).join(&zip_name);
    if zip_path.exists() {
        std::fs::remove_file(&zip_path)?;
    }

    store.snapshots.remove(idx);
    store.save(&current_dir)?;
    ui.success(&format!("Deleted {}", snap_id));
    Ok(())
}

/// Batch clean historical versions.
pub async fn handle_clean(
    ui: &CliUi,
    keep: Option<i32>,
    before: Option<String>,
    yes: bool,
) -> Result<()> {
    ui.section("Clean", "🧹");
    let current_dir = env::current_dir()?;
    let mut store = SnapshotStore::load(&current_dir)?;

    if store.snapshots.is_empty() {
        ui.info("No versions to clean.");
        return Ok(());
    }

    if keep.is_none() && before.is_none() {
        ui.error("Please specify --keep <N> or --before <date>");
        return Ok(());
    }

    let to_delete: Vec<usize> = if let Some(k) = keep {
        if k < 0 {
            ui.error("--keep cannot be negative");
            return Ok(());
        }
        let k = k as usize;
        if store.snapshots.len() <= k {
            ui.info("Nothing to clean.");
            return Ok(());
        }
        (0..store.snapshots.len() - k).collect()
    } else {
        let cutoff = parse_filter_date(before.as_deref().unwrap())
            .ok_or_else(|| anyhow::anyhow!("Invalid date format. Use YYYY-MM or YYYY-MM-DD"))?;
        store
            .snapshots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.timestamp.date_naive() < cutoff)
            .map(|(i, _)| i)
            .collect()
    };

    if to_delete.is_empty() {
        ui.info("No versions match the criteria.");
        return Ok(());
    }

    let total_size: u64 = to_delete
        .iter()
        .map(|&i| store.snapshots[i].zip_size_bytes)
        .sum();

    if !yes {
        let msg = format!(
            "Delete {} versions, freeing ~{}?",
            to_delete.len(),
            backup::format_size(total_size)
        );
        if !dialoguer::Confirm::new()
            .with_prompt(msg)
            .default(false)
            .interact()?
        {
            ui.info("Cancelled.");
            return Ok(());
        }
    }

    // Delete zip files (reverse order to keep indices valid)
    for &idx in to_delete.iter().rev() {
        let zip_path =
            SnapshotStore::snapshots_dir(&current_dir).join(&store.snapshots[idx].zip_name);
        if zip_path.exists() {
            std::fs::remove_file(&zip_path).ok();
        }
        store.snapshots.remove(idx);
    }
    store.save(&current_dir)?;
    ui.success(&format!(
        "Deleted {} versions, freed ~{}",
        to_delete.len(),
        backup::format_size(total_size)
    ));
    Ok(())
}

/// Show details of a specific version.
pub async fn handle_show(ui: &CliUi, version: &str) -> Result<()> {
    ui.section("Version Details", "📌");
    let current_dir = env::current_dir()?;
    let store = SnapshotStore::load(&current_dir)?;

    let snap = store
        .find_by_id(version)
        .or_else(|| store.snapshots.iter().find(|s| s.id.starts_with(version)))
        .ok_or_else(|| anyhow::anyhow!("Version '{}' not found", version))?;

    ui.key_values_str(
        "Snapshot Meta",
        &[
            ("ID", &snap.id),
            ("Date", &snap.timestamp.to_string()),
            ("Description", snap.description.as_deref().unwrap_or("None")),
            ("Files", &snap.file_count.to_string()),
            ("Archive", &snap.zip_name),
            ("Size", &backup::format_size(snap.zip_size_bytes)),
        ],
    );
    Ok(())
}

/// Compare two versions (defaults to last two if no args).
pub async fn handle_diff(ui: &CliUi, from: Option<String>, to: Option<String>) -> Result<()> {
    ui.section("Version Diff", "↔");
    let current_dir = env::current_dir()?;
    let store = SnapshotStore::load(&current_dir)?;

    if store.snapshots.len() < 2 {
        ui.error("Need at least 2 versions to compare.");
        return Ok(());
    }

    // Resolve versions
    let (snap_from, snap_to) = if let (Some(f), Some(t)) = (from.as_deref(), to.as_deref()) {
        let sf = store
            .find_by_id(f)
            .or_else(|| store.snapshots.iter().find(|s| s.id.starts_with(f)))
            .ok_or_else(|| anyhow::anyhow!("Version '{}' not found", f))?;
        let st = store
            .find_by_id(t)
            .or_else(|| store.snapshots.iter().find(|s| s.id.starts_with(t)))
            .ok_or_else(|| anyhow::anyhow!("Version '{}' not found", t))?;
        (sf, st)
    } else if from.is_some() && to.is_none() {
        ui.error("Please provide both versions, or omit both to compare the last two.");
        return Ok(());
    } else {
        let len = store.snapshots.len();
        (&store.snapshots[len - 2], &store.snapshots[len - 1])
    };

    let from_files = &snap_from.file_hashes;
    let to_files = &snap_to.file_hashes;

    let mut added_files = Vec::new();
    let mut modified_files = Vec::new();
    let mut removed_files = Vec::new();

    for (path, hash) in to_files {
        if let Some(old_hash) = from_files.get(path) {
            if old_hash != hash {
                modified_files.push(path.clone());
            }
        } else {
            added_files.push(path.clone());
        }
    }
    for path in from_files.keys() {
        if !to_files.contains_key(path) {
            removed_files.push(path.clone());
        }
    }

    ui.info(&format!("Comparing {} -> {}", snap_from.id, snap_to.id));
    ui.info(&format!(
        "Left:  {}",
        snap_from.description.as_deref().unwrap_or("-")
    ));
    ui.info(&format!(
        "Right: {}",
        snap_to.description.as_deref().unwrap_or("-")
    ));

    if added_files.is_empty() && modified_files.is_empty() && removed_files.is_empty() {
        ui.info("No file differences between these versions.");
        return Ok(());
    }

    let mut rows = Vec::new();
    for f in &added_files {
        rows.push(vec!["Added".to_string(), f.clone()]);
    }
    for f in &modified_files {
        rows.push(vec!["Modified".to_string(), f.clone()]);
    }
    for f in &removed_files {
        rows.push(vec!["Removed".to_string(), f.clone()]);
    }

    ui.table("File Changes", &["STATUS", "FILE"], &rows, "diff");
    ui.info(&format!(
        "Summary: +{} added, ~{} modified, -{} removed",
        added_files.len(),
        modified_files.len(),
        removed_files.len()
    ));
    Ok(())
}

/// Parse a date string (YYYY-MM or YYYY-MM-DD) into a NaiveDate.
fn parse_filter_date(raw: &str) -> Option<chrono::NaiveDate> {
    if let Ok(d) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        return Some(d);
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(&format!("{}-01", raw), "%Y-%m-%d") {
        return Some(d);
    }
    None
}
