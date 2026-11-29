//! Core commands: init, save, snap, config, lang, ask.

use crate::backup::{self, BackupConfig};
use crate::snapshot::SnapshotStore;
use anyhow::Result;
use std::env;
use std::io::{BufRead, Write};
use vibe_core::ui::CliUi;

/// Initialize vv in the current project directory.
pub async fn handle_init(ui: &CliUi, cloud: Option<String>, local: Option<String>) -> Result<()> {
    let lang = crate::config::get_language();
    ui.section(&crate::i18n::t("init_section", &lang), "⚙");
    let current_dir = env::current_dir()?;
    let project_name = current_dir
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();

    // Only lightweight identity/settings live inside the project.
    crate::snapshot::ProjectIdentity::init(&current_dir)?;

    // Create .v-cli-ignore if missing
    let ignore_path = current_dir.join(".v-cli-ignore");
    if !ignore_path.exists() {
        let default_content = "# v-cli ignore rules\n# Syntax: same as .gitignore\n\n\
            .v-cli/\nnode_modules/\n.git/\ntarget/\ndist/\n.env\n*.log\n__pycache__/\n\
            .DS_Store\n*.pyc\nvenv/\n.next/\n";
        std::fs::write(&ignore_path, default_content)?;
        ui.success(&crate::i18n::t("created_vibeignore", &lang));
    } else {
        ui.info(&crate::i18n::t("vibeignore_exists", &lang));
    }

    // Do not reset explicit choices on reinitialization.
    let mut bcfg = BackupConfig::load_project(&current_dir)?;

    // Local backup
    if let Some(ref lp) = local {
        let local_root = crate::snapshot::absolute_path(std::path::Path::new(lp))?;
        anyhow::ensure!(
            !local_root.starts_with(dunce::canonicalize(&current_dir)?),
            "Archive root must be outside the project"
        );
        bcfg.local_backup_path = Some(local_root.to_string_lossy().into_owned());
        ui.success(&format!("Local backup directory: {}", local_root.display()));
    } else {
        let local_root = backup::resolve_local_backup_root(&BackupConfig::load(&current_dir)?);
        ui.success(&format!("Local backup directory: {}", local_root.display()));
    }

    // Cloud setup
    if let Some(ref cp) = cloud {
        let cloud_path = std::path::PathBuf::from(cp);
        if cloud_path.exists() && cloud_path.is_dir() {
            bcfg.set_cloud_path(&cloud_path)?;
            let cloud_backup = backup::resolve_cloud_backup_root(&cloud_path);
            ui.success(&format!("Cloud root: {}", cloud_path.display()));
            ui.info(&format!("Cloud backup dir: {}", cloud_backup.display()));
        } else {
            anyhow::bail!("Cloud path not found: {}", cp);
        }
    } else {
        ui.info("Cloud copies are opt-in: `vv backup set-cloud <path>`. Documents may already be managed by your OS cloud client.");
    }

    bcfg.save(&current_dir)?;

    SnapshotStore::init_dir(&current_dir)?;
    ui.success(&format!(
        "External archive store: {}",
        SnapshotStore::snapshots_dir(&current_dir)?.display()
    ));
    ui.info(&format!(
        "Project: {}  Ready to run `vv save`",
        project_name
    ));
    Ok(())
}

fn confirm_save<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    prompt: &str,
    invalid_message: &str,
) -> Result<bool> {
    loop {
        write!(writer, "{} ", prompt)?;
        writer.flush()?;

        let mut input = String::new();
        if reader.read_line(&mut input)? == 0 {
            return Ok(false);
        }

        match input.trim() {
            value if value.eq_ignore_ascii_case("y") => return Ok(true),
            value if value.eq_ignore_ascii_case("n") => return Ok(false),
            _ => writeln!(writer, "{}", invalid_message)?,
        }
    }
}

/// Save one authoritative external ZIP, then optionally copy it to a sync folder.
pub async fn handle_save(
    ui: &CliUi,
    tag: Option<String>,
    message: Option<String>,
    no_hooks: bool,
    yes: bool,
) -> Result<()> {
    let lang = crate::config::get_language();
    ui.section(&crate::i18n::t("save_section", &lang), "💾");
    let current_dir = env::current_dir()?;

    if !crate::snapshot::ProjectIdentity::path(&current_dir).exists() {
        anyhow::bail!(crate::i18n::t("not_initialized", &lang));
    }
    let _lock = SnapshotStore::lock(&current_dir)?;
    let mut store = SnapshotStore::load(&current_dir)?;

    let new_id = match tag {
        Some(tag) => tag,
        None => backup::resolve_version_id(&current_dir, &store)?,
    };
    if store.find_by_id(&new_id).is_some() {
        anyhow::bail!("Version id '{}' already exists", new_id);
    }

    let version_update = crate::version_file::VersionUpdate::prepare(&current_dir, &new_id)?;
    let mut files_to_pack = SnapshotStore::collect_packable_files(&current_dir, ui)?;
    version_update.add_to_scope(&current_dir, &mut files_to_pack);
    let mut largest_files = files_to_pack
        .iter()
        .map(|path| {
            let size = match version_update.content_for(path) {
                Some(bytes) => bytes.len() as u64,
                None => std::fs::metadata(path)?.len(),
            };
            Ok((path, size))
        })
        .collect::<Result<Vec<_>>>()?;
    largest_files.sort_by(|(path_a, size_a), (path_b, size_b)| {
        size_b.cmp(size_a).then_with(|| path_a.cmp(path_b))
    });

    let rows = largest_files
        .iter()
        .take(5)
        .enumerate()
        .map(|(index, (path, size))| {
            let relative = path.strip_prefix(&current_dir).unwrap_or(path);
            vec![
                (index + 1).to_string(),
                backup::format_size(*size),
                relative.to_string_lossy().replace('\\', "/"),
            ]
        })
        .collect::<Vec<_>>();
    ui.table(
        &crate::i18n::t("largest_files_title", &lang),
        &[
            &crate::i18n::t("col_rank", &lang),
            &crate::i18n::t("col_size", &lang),
            &crate::i18n::t("col_file", &lang),
        ],
        &rows,
        "📦",
    );

    let bcfg = BackupConfig::load(&current_dir)?;
    let archive_dir = SnapshotStore::snapshots_dir(&current_dir)?;
    let total_size = largest_files.iter().try_fold(0u64, |sum, (_, size)| {
        sum.checked_add(*size)
            .ok_or_else(|| anyhow::anyhow!("File size overflow"))
    })?;
    ui.info(&format!(
        "Save scope: {} files, {}. Archive store: {}",
        files_to_pack.len(),
        backup::format_size(total_size),
        archive_dir.display()
    ));
    ui.info(&format!(
        "VERSION will be updated to: {new_id} (only after the local archive is saved)"
    ));
    ui.info(&format!(
        "Optional cloud copy: {} (upload not verified)",
        bcfg.cloud_path.as_deref().unwrap_or("not configured")
    ));

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let confirmed = yes
        || confirm_save(
            &mut reader,
            &mut writer,
            &crate::i18n::t("save_confirm_prompt", &lang),
            &crate::i18n::t("save_confirm_invalid", &lang),
        )?;
    drop(reader);
    drop(writer);
    if !confirmed {
        ui.warn(&crate::i18n::t("cancelled", &lang));
        return Ok(());
    }

    let snapshot = store
        .create_snapshot_from_files(
            &current_dir,
            &new_id,
            message,
            files_to_pack,
            &version_update,
            ui,
        )
        .await?;

    ui.info(&format!("ID: {}", snapshot.id));
    if let Some(ref msg) = snapshot.description {
        ui.info(&format!("Description: {}", msg));
    }
    ui.info(&format!(
        "Files: {}, Size: {}",
        snapshot.file_count,
        backup::format_size(snapshot.total_size_bytes)
    ));

    let archive = archive_dir.join(&snapshot.archive_name);
    if let Some(cloud_root) = bcfg.cloud_path.as_ref() {
        match backup::sync_to_cloud(
            &archive,
            &snapshot,
            &current_dir,
            std::path::Path::new(cloud_root),
        ) {
            Ok(dest) => ui.success(&format!(
                "Copied to cloud sync folder (upload not verified): {}",
                dest.display()
            )),
            Err(e) => ui.warn(&format!("Cloud ZIP replica failed: {}", e)),
        }
    } else {
        ui.info("No cloud configured. Run `vv backup cloud-select` to enable.");
    }

    ui.success("Version saved.");

    if !no_hooks {
        let ctx = crate::hooks::context_for_snapshot("after-save", &current_dir, &snapshot)?;
        crate::hooks::run_event("after-save", &ctx, ui)?;
    }
    Ok(())
}

/// `snap` is an alias of the same save workflow.
pub async fn handle_snap(
    ui: &CliUi,
    tag: Option<String>,
    message: Option<String>,
    no_hooks: bool,
    yes: bool,
) -> Result<()> {
    handle_save(ui, tag, message, no_hooks, yes).await
}

/// Handle hook subcommands.
pub async fn handle_hook(ui: &CliUi, action: crate::cli::HookAction) -> Result<()> {
    match action {
        crate::cli::HookAction::List => crate::hooks::list_hooks(ui),
        crate::cli::HookAction::Add { event, cmd } => {
            let cmd = cmd.join(" ");
            crate::hooks::add_hook(&event, &cmd, ui)?;
        }
        crate::cli::HookAction::Remove { event, index } => {
            crate::hooks::remove_hook(&event, index, ui)?;
        }
        crate::cli::HookAction::Run { event } => {
            crate::hooks::run_latest(&event, ui)?;
        }
    }
    Ok(())
}

/// Handle configuration subcommands.
pub async fn handle_config(
    ui: &CliUi,
    action: Option<crate::cli::ConfigAction>,
    show: bool,
    _list_profiles: bool,
    ai: bool,
    _ai_profile: Option<String>,
    ai_use: Option<String>,
    _ai_new: bool,
    ai_provider: Option<String>,
    ai_model: Option<String>,
    ai_key: Option<String>,
    ai_base_url: Option<String>,
) -> Result<()> {
    ui.section("Configuration", "⚙");
    let current_dir = env::current_dir()?;
    let manager = vibe_core::config::ConfigManager::new("vv");

    // Handle AI configuration - use vc's profile system
    if ai {
        // Load vc's config to access AI profiles
        let vc_manager = vibe_core::config::ConfigManager::new("vc");
        let vc_global_path = vc_manager
            .global_config_path()
            .ok_or_else(|| anyhow::anyhow!("Cannot locate vc global config"))?;

        if !vc_global_path.exists() {
            ui.warn("No AI profiles found. Please run `vc config --ai` first to create profiles.");
            ui.info("vc and vv share the same AI profile system.");
            return Ok(());
        }

        // Load vc's global config to read profiles
        #[derive(serde::Deserialize)]
        struct VcGlobal {
            #[serde(default)]
            ai_profiles: Vec<VcProfile>,
        }

        #[derive(serde::Deserialize)]
        struct VcProfile {
            id: String,
            name: String,
            provider: String,
            model: String,
            #[allow(dead_code)]
            base_url: String,
            api_key: String,
        }

        let vc_global: VcGlobal = vibe_core::config::ConfigManager::load_toml(&vc_global_path)
            .unwrap_or(VcGlobal {
                ai_profiles: vec![],
            });

        if vc_global.ai_profiles.is_empty() {
            ui.warn("No AI profiles found. Please run `vc config --ai` first.");
            return Ok(());
        }

        ui.section("Available AI Profiles", "list");
        for profile in &vc_global.ai_profiles {
            let key_status = if profile.api_key.is_empty() {
                "✗"
            } else {
                "✓"
            };
            ui.info(&format!(
                "  {} - {} ({}/{}) [key: {}]",
                profile.id, profile.name, profile.provider, profile.model, key_status
            ));
        }

        ui.info("");
        ui.info("To create or manage profiles, use: vc config --ai");
        ui.info("To switch profile for this project, use: vv config --ai-use <profile-id>");

        return Ok(());
    }

    // Handle AI profile switching
    if let Some(profile_id) = ai_use {
        // Load vc's config
        let vc_manager = vibe_core::config::ConfigManager::new("vc");
        let vc_global_path = vc_manager
            .global_config_path()
            .ok_or_else(|| anyhow::anyhow!("Cannot locate vc global config"))?;

        #[derive(serde::Deserialize)]
        struct VcGlobal {
            #[serde(default)]
            ai_profiles: Vec<VcProfile>,
        }

        #[derive(serde::Deserialize)]
        struct VcProfile {
            id: String,
            name: String,
        }

        let vc_global: VcGlobal = vibe_core::config::ConfigManager::load_toml(&vc_global_path)
            .unwrap_or(VcGlobal {
                ai_profiles: vec![],
            });

        let profile = vc_global
            .ai_profiles
            .iter()
            .find(|p| p.id == profile_id || p.id.starts_with(&profile_id))
            .ok_or_else(|| anyhow::anyhow!("Profile '{}' not found", profile_id))?;

        // Save to vv's project config (using vc's format)
        #[derive(serde::Serialize, serde::Deserialize, Default)]
        struct VvProjectConfig {
            #[serde(default)]
            active_profile_id: String,
        }

        let vv_project_path = manager.project_config_path(&current_dir);
        let mut vv_project: VvProjectConfig = if vv_project_path.exists() {
            vibe_core::config::ConfigManager::load_toml(&vv_project_path).unwrap_or_default()
        } else {
            VvProjectConfig::default()
        };

        vv_project.active_profile_id = profile.id.clone();
        vibe_core::config::ConfigManager::save_toml(&vv_project_path, &vv_project)?;

        ui.success(&format!("Switched to profile: {}", profile.name));
        return Ok(());
    }

    // Handle individual AI field updates - not supported
    if ai_provider.is_some() || ai_model.is_some() || ai_key.is_some() || ai_base_url.is_some() {
        ui.warn("Direct AI configuration via flags is not supported.");
        ui.info("Please use: vc config --ai");
        return Ok(());
    }

    // Default to show if no action specified
    if show || action.is_none() {
        show_config(&manager, &current_dir, ui)?;
        return Ok(());
    }

    match action.unwrap() {
        crate::cli::ConfigAction::Show => {
            // Already handled above
            Ok(())
        }
        crate::cli::ConfigAction::Set { key, value } => {
            let mut cfg: crate::config::VvConfig =
                manager.load_merged(Some(&current_dir))?.unwrap_or_default();
            match key.as_str() {
                "max_files_per_snapshot" => {
                    cfg.max_files_per_snapshot = Some(value.parse()?);
                }
                "language" => cfg.language = value.clone(),
                _ => {
                    ui.warn(&format!("Unknown config key: {}", key));
                    return Ok(());
                }
            }
            vibe_core::config::ConfigManager::save_toml(
                &manager.project_config_path(&current_dir),
                &cfg,
            )?;
            ui.success(&format!("Set {} = {}", key, value));
            Ok(())
        }
    }
}

/// Handle language setting.
pub async fn handle_lang(ui: &CliUi, language: Option<String>, list_languages: bool) -> Result<()> {
    let current_lang = crate::config::get_language();
    ui.section(&crate::i18n::t("language_section", &current_lang), "🌐");

    let supported = vibe_core::i18n::I18n::supported_language_labels();

    if list_languages {
        ui.info(&crate::i18n::t("supported_languages", &current_lang));
        for (i, (code, name)) in supported.iter().enumerate() {
            ui.info(&format!("  {}. {} ({})", i + 1, name, code));
        }
        return Ok(());
    }

    if let Some(lang) = language {
        let normalized = vibe_core::i18n::I18n::normalize_language(&lang);
        if vibe_core::i18n::I18n::validate_language(&normalized) {
            let manager = vibe_core::config::ConfigManager::new("vv");
            if let Some(path) = manager.global_config_path() {
                let mut cfg: crate::config::VvConfig =
                    vibe_core::config::ConfigManager::load_toml(&path).unwrap_or_default();
                cfg.language = normalized.clone();
                vibe_core::config::ConfigManager::save_toml(&path, &cfg).map_err(|error| {
                    anyhow::anyhow!(crate::i18n::tf(
                        "language_save_failed",
                        &current_lang,
                        &[("error", &error.to_string())]
                    ))
                })?;
            }
            ui.success(&crate::i18n::tf(
                "language_set",
                &normalized,
                &[("language", &normalized)],
            ));
        } else {
            ui.warn(&crate::i18n::tf(
                "unsupported_language",
                &current_lang,
                &[("language", &lang)],
            ));
        }
    } else {
        ui.info(&crate::i18n::tf(
            "current_language",
            &current_lang,
            &[("language", &current_lang)],
        ));
        ui.info(&crate::i18n::t("language_usage", &current_lang));
    }
    Ok(())
}

/// Handle AI question.
pub async fn handle_ask(ui: &CliUi, question: Vec<String>, _copy_answer: bool) -> Result<()> {
    ui.section("AI Ask", "🤖");
    let question_text = question.join(" ").trim().to_string();
    if question_text.is_empty() {
        ui.error("Please provide a question.");
        return Ok(());
    }

    let current_dir = env::current_dir()?;
    ui.info(&format!("Q: {}", question_text));

    // Build context
    let store = SnapshotStore::load(&current_dir).unwrap_or_default();
    let version_count = store.snapshots.len();
    let latest = store
        .snapshots
        .last()
        .map(|s| s.id.clone())
        .unwrap_or_else(|| "none".to_string());

    let system_prompt = format!(
        "You are the vibe-version (vv) assistant.\n\
        Current project: {}\n\
        Version count: {}\n\
        Latest version: {}\n\
        Storage: self-contained ZIPs in system Documents/VibeVersions/<name>--<projectUUID>; no project-local versions.json or snapshots directory.\n\
        `vv list --rescan` rebuilds the external index. `vv projects` lists archived projects.\n\
        `vv list --store <project-archive-directory>` works without the original project.\n\
        `vv restore --archive <zip> --dir <new-or-empty-directory>` verifies and restores a standalone ZIP.\n\
        Never suggest restore --clean or overwriting nonempty targets. Cloud-folder copies do not prove upload.\n\
        Answer questions about version management, project configuration, and vv CLI usage.",
        current_dir
            .file_name()
            .unwrap_or_default()
            .to_string_lossy(),
        version_count,
        latest
    );

    // Try AI call
    let ctx = vibe_core::config::provider::Context {
        cli_provider: None,
        cli_model: None,
        project_config_provider: None,
        project_config_model: None,
        global_config_provider: None,
        global_config_model: None,
    };

    let ai_settings = vibe_core::config::provider::ProfileManager::resolve_ai_settings(&ctx);
    if ai_settings.api_key.is_none() {
        ui.warn("No AI API key configured. Set up with `vv config set ai_provider <provider>`");
        ui.info("Or set environment variable (e.g. OPENAI_API_KEY)");
        return Ok(());
    }

    let answer = crate::ai::ask_ai(&question_text, &system_prompt, &ai_settings).await;
    match answer {
        Some(text) => {
            ui.panel("AI Answer", &text, "ai", vibe_core::ui::Tone::Info);
        }
        None => {
            ui.warn("AI did not return a response. Check your API key and model settings.");
        }
    }
    Ok(())
}

/// Show current configuration with AI profiles (unified with vc).
fn show_config(
    manager: &vibe_core::config::ConfigManager,
    project_root: &std::path::Path,
    ui: &CliUi,
) -> Result<()> {
    #[derive(serde::Deserialize, Default)]
    struct VcGlobal {
        #[serde(default)]
        ai_profiles: Vec<VcProfile>,
    }

    #[derive(serde::Deserialize)]
    struct VcProfile {
        id: String,
        name: String,
        provider: String,
        model: String,
        base_url: String,
        api_key: String,
    }

    #[derive(serde::Deserialize, Default)]
    struct VvProject {
        #[serde(default)]
        active_profile_id: String,
    }

    // Load vv config
    let vv_cfg: crate::config::VvConfig =
        manager.load_merged(Some(project_root))?.unwrap_or_default();

    // Load backup config
    let bcfg = BackupConfig::load(project_root)?;
    let local_root = backup::resolve_local_backup_root(&bcfg);
    let cloud_root = backup::get_configured_cloud(&bcfg);

    // Load vc profiles
    let vc_manager = vibe_core::config::ConfigManager::new("vc");
    let vc_global: VcGlobal = if let Some(vc_path) = vc_manager.global_config_path() {
        vibe_core::config::ConfigManager::load_toml(&vc_path).unwrap_or_default()
    } else {
        VcGlobal::default()
    };

    // Load vv project config
    let vv_project_path = manager.project_config_path(project_root);
    let vv_project: VvProject = if vv_project_path.exists() {
        vibe_core::config::ConfigManager::load_toml(&vv_project_path).unwrap_or_default()
    } else {
        VvProject::default()
    };

    // Find active profile
    let active_profile = if !vv_project.active_profile_id.is_empty() {
        vc_global
            .ai_profiles
            .iter()
            .find(|p| p.id == vv_project.active_profile_id)
            .or_else(|| vc_global.ai_profiles.first())
    } else {
        vc_global.ai_profiles.first()
    };

    let active_profile_name = active_profile
        .as_ref()
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "(not set)".to_string());

    let effective_provider = active_profile
        .as_ref()
        .map(|p| p.provider.clone())
        .unwrap_or_else(|| "(not set)".to_string());

    let effective_model = active_profile
        .as_ref()
        .map(|p| p.model.clone())
        .unwrap_or_else(|| "(not set)".to_string());

    let effective_base_url = active_profile
        .as_ref()
        .map(|p| p.base_url.clone())
        .unwrap_or_else(|| "(not set)".to_string());

    let api_format = if let Some(p) = active_profile.as_ref() {
        vibe_core::config::provider::ProviderDefaults::for_provider(&p.provider)
            .api_format
            .as_str()
            .to_string()
    } else {
        "(not set)".to_string()
    };

    let (key_source, current_key) = if let Some(p) = active_profile.as_ref() {
        if !p.api_key.is_empty() {
            (format!("profile {}", p.id), mask_secret(&p.api_key))
        } else {
            let defaults = vibe_core::config::provider::ProviderDefaults::for_provider(&p.provider);
            if let Ok(key) = std::env::var(&defaults.api_key_env) {
                if !key.is_empty() {
                    (defaults.api_key_env.clone(), mask_secret(&key))
                } else {
                    ("missing".to_string(), "(not set)".to_string())
                }
            } else {
                ("missing".to_string(), "(not set)".to_string())
            }
        }
    } else {
        ("missing".to_string(), "(not set)".to_string())
    };

    ui.key_values(
        "Current Configuration",
        &[
            ("Project Root", project_root.display().to_string()),
            (
                "Snapshot Dir",
                crate::snapshot::SnapshotStore::snapshots_dir(project_root)?
                    .display()
                    .to_string(),
            ),
            ("Ignore Rules", vv_cfg.use_ignore_rules.to_string()),
            ("Format", "Self-contained ZIP (SHA-256)".to_string()),
            ("Local Backup", local_root.display().to_string()),
            (
                "Cloud Root",
                cloud_root
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "(not set)".to_string()),
            ),
            (
                "Managed Clouds",
                bcfg.managed_cloud_paths().len().to_string(),
            ),
            ("Active AI Profile", active_profile_name),
            ("Effective Provider", effective_provider),
            ("Effective Model", effective_model),
            ("Effective Base URL", effective_base_url),
            ("Effective Protocol", api_format),
            ("Key Source", key_source),
            ("AI Key", current_key),
        ],
        "config",
    );

    // Show all profiles
    if vc_global.ai_profiles.is_empty() {
        ui.warn("No AI profiles found. Run `vc config --ai` to create one.");
        return Ok(());
    }

    ui.section("Saved AI Profiles", "list");
    for profile in &vc_global.ai_profiles {
        let is_current = vv_project.active_profile_id == profile.id;
        let marker = if is_current {
            "[CURRENT]"
        } else {
            "[INACTIVE]"
        };

        let defaults =
            vibe_core::config::provider::ProviderDefaults::for_provider(&profile.provider);
        let key_display = if profile.api_key.is_empty() {
            format!("(not set) {}", defaults.api_key_env)
        } else {
            mask_secret(&profile.api_key)
        };

        ui.key_values(
            &format!("{} {}", marker, profile.name),
            &[
                ("provider", profile.provider.clone()),
                ("model", profile.model.clone()),
                ("base_url", profile.base_url.clone()),
                ("key", key_display),
            ],
            "ai",
        );
    }

    Ok(())
}

fn mask_secret(secret: &str) -> String {
    if secret.len() <= 8 {
        "*".repeat(secret.len())
    } else {
        format!("{}...{}", &secret[..4], &secret[secret.len() - 4..])
    }
}

#[cfg(test)]
mod tests {
    use super::confirm_save;
    use std::io::Cursor;

    fn run_confirmation(input: &str) -> (bool, String) {
        let mut reader = Cursor::new(input.as_bytes());
        let mut output = Vec::new();
        let result = confirm_save(&mut reader, &mut output, "Continue?", "Invalid input.")
            .expect("confirmation should succeed");
        (result, String::from_utf8(output).unwrap())
    }

    #[test]
    fn save_confirmation_accepts_y_case_insensitively() {
        assert!(run_confirmation("y\n").0);
        assert!(run_confirmation("Y\n").0);
    }

    #[test]
    fn save_confirmation_accepts_n_case_insensitively() {
        assert!(!run_confirmation("n\n").0);
        assert!(!run_confirmation("N\n").0);
    }

    #[test]
    fn save_confirmation_reprompts_for_empty_or_other_input() {
        let (confirmed, output) = run_confirmation("\nanything\nY\n");
        assert!(confirmed);
        assert_eq!(output.matches("Continue?").count(), 3);
        assert_eq!(output.matches("Invalid input.").count(), 2);
    }

    #[test]
    fn save_confirmation_cancels_safely_on_eof() {
        assert!(!run_confirmation("").0);
    }
}
