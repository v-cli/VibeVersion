//! Backup subcommands: show, set-local, set-cloud, cloud-list, cloud-select, cloud-use, cloud-remove.

use crate::backup::{self, BackupConfig};
use crate::cli::BackupAction;
use crate::snapshot::SnapshotStore;
use anyhow::Result;
use std::env;
use vibe_core::ui::CliUi;

/// Handle backup group command.
pub async fn handle_backup(ui: &CliUi, action: Option<BackupAction>) -> Result<()> {
    let current_dir = env::current_dir()?;
    match action {
        None | Some(BackupAction::Show) => show_backup(ui, &current_dir).await,
        Some(BackupAction::SetLocal { path }) => set_local(ui, &path).await,
        Some(BackupAction::SetCloud { path }) => set_cloud(ui, &current_dir, &path).await,
        Some(BackupAction::CloudList) => cloud_list(ui, &current_dir).await,
        Some(BackupAction::CloudSelect) => cloud_select(ui, &current_dir).await,
        Some(BackupAction::CloudUse { target }) => cloud_use(ui, &current_dir, &target).await,
        Some(BackupAction::CloudRemove { target }) => cloud_remove(ui, &current_dir, &target).await,
    }
}

async fn show_backup(ui: &CliUi, project_root: &std::path::Path) -> Result<()> {
    ui.section("Backup Configuration", "📁");
    let bcfg = BackupConfig::load(project_root)?;
    let local_root = backup::resolve_local_backup_root(&bcfg);
    let cloud_root = backup::get_configured_cloud(&bcfg);
    let cloud_backup = cloud_root
        .as_ref()
        .map(|p| backup::resolve_cloud_backup_root(p));
    let managed = bcfg.managed_cloud_paths();
    let initialized = crate::snapshot::ProjectIdentity::path(project_root).is_file();

    ui.key_values(
        "Backup Paths",
        &[
            ("Project Dir", project_root.display().to_string()),
            (
                "External Project Archives",
                if initialized {
                    SnapshotStore::snapshots_dir(project_root)?
                        .display()
                        .to_string()
                } else {
                    "(not initialized, run vv init)".to_string()
                },
            ),
            ("Local Backup", local_root.display().to_string()),
            (
                "Cloud Root",
                cloud_root
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or("(not set)".to_string()),
            ),
            (
                "Cloud Backup",
                cloud_backup
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or("(not set)".to_string()),
            ),
            ("Managed Clouds", managed.len().to_string()),
        ],
        "backup",
    );

    if !managed.is_empty() {
        let active = bcfg.cloud_path.as_deref().unwrap_or("");
        let rows: Vec<Vec<String>> = managed
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let marker = if !active.is_empty() && active.to_lowercase() == p.to_lowercase() {
                    "●"
                } else {
                    " "
                };
                vec![format!("{}", i + 1), marker.to_string(), p.clone()]
            })
            .collect();
        ui.table(
            "Managed Cloud Paths",
            &["#", "ACTIVE", "PATH"],
            &rows,
            "backup",
        );
    }
    Ok(())
}

async fn set_local(ui: &CliUi, path: &str) -> Result<()> {
    ui.section("Set Local Backup", "📁");
    let local_root = crate::snapshot::absolute_path(std::path::Path::new(path))?;
    let project = dunce::canonicalize(env::current_dir()?)?;
    anyhow::ensure!(
        !local_root.starts_with(&project),
        "Archive root must be outside the project"
    );
    std::fs::create_dir_all(&local_root)?;

    let bcfg = BackupConfig {
        local_backup_path: Some(local_root.display().to_string()),
        ..BackupConfig::default()
    };
    bcfg.save_global()?;

    ui.success(&format!(
        "Global archive root set: {}",
        local_root.display()
    ));
    ui.info("Existing ZIPs are not moved. Project-local settings and VV_ARCHIVE_ROOT take precedence. Copy your project archive folders to the new root before using it.");
    Ok(())
}

async fn set_cloud(ui: &CliUi, project_root: &std::path::Path, path: &str) -> Result<()> {
    ui.section("Set Cloud", "☁");
    let cloud_path = std::path::PathBuf::from(path);
    if !cloud_path.exists() || !cloud_path.is_dir() {
        ui.error(&format!("Path not found: {}", path));
        return Ok(());
    }

    let mut bcfg = BackupConfig::load_project(project_root)?;
    bcfg.set_cloud_path(&cloud_path)?;
    bcfg.save(project_root)?;

    let cloud_backup = backup::resolve_cloud_backup_root(&cloud_path);
    ui.success(&format!("Cloud root set: {}", cloud_path.display()));
    ui.success(&format!("Cloud backup dir: {}", cloud_backup.display()));
    Ok(())
}

async fn cloud_list(ui: &CliUi, project_root: &std::path::Path) -> Result<()> {
    ui.section("Cloud Paths", "☁");
    let bcfg = BackupConfig::load(project_root)?;
    let managed = bcfg.managed_cloud_paths();
    let detected = backup::detect_cloud_drives();

    if managed.is_empty() {
        ui.info("No managed cloud paths.");
    } else {
        let active = bcfg.cloud_path.as_deref().unwrap_or("");
        let rows: Vec<Vec<String>> = managed
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let marker = if !active.is_empty() && active.to_lowercase() == p.to_lowercase() {
                    "●"
                } else {
                    " "
                };
                vec![format!("{}", i + 1), marker.to_string(), p.clone()]
            })
            .collect();
        ui.table("Managed", &["#", "ACTIVE", "PATH"], &rows, "backup");
    }

    if detected.is_empty() {
        ui.info("No cloud drives auto-detected.");
    } else {
        let rows: Vec<Vec<String>> = detected
            .iter()
            .enumerate()
            .map(|(i, (name, path))| {
                vec![
                    format!("{}", i + 1),
                    name.clone(),
                    path.display().to_string(),
                ]
            })
            .collect();
        ui.table("Auto-Detected", &["#", "NAME", "PATH"], &rows, "backup");
    }
    Ok(())
}

async fn cloud_select(ui: &CliUi, project_root: &std::path::Path) -> Result<()> {
    ui.section("Select Cloud", "☁");
    let drives = backup::detect_cloud_drives();
    if drives.is_empty() {
        ui.error("No cloud drives detected on this machine.");
        return Ok(());
    }

    ui.info("Detected cloud drives:");
    for (i, (name, path)) in drives.iter().enumerate() {
        ui.info(&format!("  {}. {:14} {}", i + 1, name, path.display()));
    }

    let selection = dialoguer::Select::new()
        .with_prompt("Select cloud drive")
        .items(
            &drives
                .iter()
                .map(|(n, p)| format!("{} ({})", n, p.display()))
                .collect::<Vec<_>>(),
        )
        .default(0)
        .interact()?;

    let (name, path) = &drives[selection];
    let mut bcfg = BackupConfig::load_project(project_root)?;
    bcfg.set_cloud_path(path)?;
    bcfg.save(project_root)?;

    let cloud_backup = backup::resolve_cloud_backup_root(path);
    ui.success(&format!("Switched to: {} ({})", name, path.display()));
    ui.success(&format!("Cloud backup dir: {}", cloud_backup.display()));
    Ok(())
}

async fn cloud_use(ui: &CliUi, project_root: &std::path::Path, target: &str) -> Result<()> {
    ui.section("Switch Cloud", "☁");
    let mut bcfg = BackupConfig::load_project(project_root)?;
    if bcfg.managed_cloud_paths().is_empty() {
        ui.error("No managed cloud paths. Run `vv backup set-cloud <path>` first.");
        return Ok(());
    }

    let resolved = bcfg.resolve_managed_cloud_path(target)?;
    let cloud_path = std::path::PathBuf::from(&resolved);
    if !cloud_path.exists() {
        ui.error(&format!("Cloud path not accessible: {}", resolved));
        return Ok(());
    }

    bcfg.cloud_path = Some(resolved.clone());
    bcfg.save(project_root)?;

    let cloud_backup = backup::resolve_cloud_backup_root(&cloud_path);
    ui.success(&format!("Cloud root switched: {}", resolved));
    ui.success(&format!("Cloud backup dir: {}", cloud_backup.display()));
    Ok(())
}

async fn cloud_remove(ui: &CliUi, project_root: &std::path::Path, target: &str) -> Result<()> {
    ui.section("Remove Cloud Path", "☁");
    let mut bcfg = BackupConfig::load_project(project_root)?;
    if bcfg.managed_cloud_paths().is_empty() {
        ui.error("No managed cloud paths to remove.");
        return Ok(());
    }

    let removing = bcfg.resolve_managed_cloud_path(target)?;
    bcfg.cloud_paths
        .retain(|p| p.to_lowercase() != removing.to_lowercase());

    // If active cloud was removed, switch to first remaining
    if let Some(ref active) = bcfg.cloud_path {
        if active.to_lowercase() == removing.to_lowercase() {
            bcfg.cloud_path = bcfg.cloud_paths.first().cloned();
        }
    }
    bcfg.save(project_root)?;

    ui.success(&format!("Removed: {}", removing));
    if let Some(ref active) = bcfg.cloud_path {
        ui.success(&format!("Active cloud: {}", active));
    } else {
        ui.warn("No active cloud path remaining.");
    }
    Ok(())
}
