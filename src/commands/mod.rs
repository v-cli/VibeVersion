//! Command dispatch and handlers.

mod backup_cmds;
mod core_cmds;
mod version_cmds;

use crate::cli::Command;
use anyhow::Result;
use vibe_core::ui::CliUi;

/// Dispatch a parsed CLI command to its handler.
pub async fn dispatch(command: Command, ui: &CliUi) -> Result<()> {
    match command {
        Command::Capabilities | Command::Update(_) => unreachable!("handled before dispatch"),
        Command::Init { cloud, local } => core_cmds::handle_init(ui, cloud, local).await,
        Command::Save {
            tag,
            message,
            no_hooks,
            yes,
        } => core_cmds::handle_save(ui, tag, message, no_hooks, yes).await,
        Command::Snap {
            tag,
            message,
            no_hooks,
            yes,
        } => core_cmds::handle_snap(ui, tag, message, no_hooks, yes).await,
        Command::Projects => version_cmds::handle_projects(ui).await,
        Command::List {
            limit,
            search,
            since,
            until,
            rescan,
            store,
        } => version_cmds::handle_list(ui, limit, search, since, until, rescan, store).await,
        Command::Restore {
            version_id,
            archive,
            target_dir,
        } => version_cmds::handle_restore(ui, version_id, archive, target_dir).await,
        Command::Status => version_cmds::handle_status(ui).await,
        Command::Delete { version_id, yes } => {
            version_cmds::handle_delete(ui, &version_id, yes).await
        }
        Command::Clean { keep, before, yes } => {
            version_cmds::handle_clean(ui, keep, before, yes).await
        }
        Command::Show { version } => version_cmds::handle_show(ui, &version).await,
        Command::Diff {
            version_a,
            version_b,
        } => version_cmds::handle_diff(ui, version_a, version_b).await,
        Command::Config {
            action,
            show,
            list_profiles,
            ai,
            ai_profile,
            ai_use,
            ai_new,
            ai_provider,
            ai_model,
            ai_key,
            ai_base_url,
        } => {
            core_cmds::handle_config(
                ui,
                action,
                show,
                list_profiles,
                ai,
                ai_profile,
                ai_use,
                ai_new,
                ai_provider,
                ai_model,
                ai_key,
                ai_base_url,
            )
            .await
        }
        Command::Lang {
            language,
            list_languages,
        } => core_cmds::handle_lang(ui, language, list_languages).await,
        Command::Ask {
            question,
            copy_answer,
        } => core_cmds::handle_ask(ui, question, copy_answer).await,
        Command::Hook { action } => core_cmds::handle_hook(ui, action).await,
        Command::Backup { action } => backup_cmds::handle_backup(ui, action).await,
    }
}
