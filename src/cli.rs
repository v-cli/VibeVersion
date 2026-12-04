//! CLI argument definitions for vv.
//!
//! Full command tree matching the Python reference implementation:
//! - init, save/snap, list, restore, status, delete, clean, diff, config, lang, ask
//! - backup (show, set-local, set-cloud, cloud-list, cloud-select, cloud-use, cloud-remove)

use clap::{ArgGroup, Args, Parser, Subcommand};
use std::path::PathBuf;

/// VibeVersion (vv) - Zero-friction version management for any project.
#[derive(Parser, Debug)]
#[command(
    version,
    about,
    long_about = None,
    before_help = " ",
    help_template = "{before-help}{about-with-newline}\n{usage-heading} {usage}\n\n{all-args}{after-help}"
)]
pub struct Cli {
    /// Emit a Protocol v1 JSON result.
    #[arg(long, global = true)]
    pub json: bool,

    /// Disable prompts for GUI and automation callers.
    #[arg(long, global = true)]
    pub non_interactive: bool,

    /// Disable ANSI decoration.
    #[arg(long, global = true)]
    pub no_color: bool,

    /// Correlation identifier supplied by the caller.
    #[arg(long, global = true)]
    pub request_id: Option<String>,

    #[command(subcommand)]
    pub command: Option<Command>,

    /// Catch-all for smart fallback to `ask` when no subcommand matches.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
    pub fallback_args: Vec<String>,
}

#[derive(Debug, Args)]
#[command(group(ArgGroup::new("operation").required(true).args(["check", "from", "rollback", "online"])))]
pub struct UpdateArgs {
    /// Query official releases without installing.
    #[arg(long)]
    pub check: bool,
    /// Use a local signed release directory (provenance verification may contact GitHub).
    #[arg(long, requires_all = ["to", "commit", "yes"])]
    pub from: Option<PathBuf>,
    /// Expected version from the trusted release tag.
    #[arg(long, requires = "from")]
    pub to: Option<String>,
    /// Full commit SHA obtained independently from the bundle.
    #[arg(long, requires = "from")]
    pub commit: Option<String>,
    /// Create a new private managed root (never overwrite an existing directory).
    #[arg(long, requires = "from")]
    pub install_root: Option<PathBuf>,
    /// Restore the previous managed version without network access.
    #[arg(long, requires = "yes")]
    pub rollback: bool,
    /// Check, verify and install a newer official release.
    #[arg(long, requires = "yes")]
    pub online: bool,
    /// Explicitly accept main-branch rehearsal provenance for local operations.
    #[arg(long, requires = "yes", conflicts_with_all = ["check", "online"])]
    pub rehearsal: bool,
    /// Explicitly approve a managed operation.
    #[arg(long, conflicts_with = "check")]
    pub yes: bool,
}

/// Available subcommands.
#[derive(Subcommand, Debug)]
pub enum Command {
    /// Describe the Protocol v1 command surface.
    Capabilities,

    /// Check official releases or explicitly manage a signed installation.
    Update(UpdateArgs),

    /// Initialize vv in the current project.
    Init {
        /// Specify cloud sync directory path.
        #[arg(long)]
        cloud: Option<String>,

        /// Specify local backup directory path.
        #[arg(long)]
        local: Option<String>,
    },

    /// Save the current project and update VERSION after local success (alias: snap).
    Save {
        /// Version tag (e.g. "1.0.0", "v2.1.3").
        #[arg(short, long)]
        tag: Option<String>,

        /// Snapshot description / message.
        #[arg(short, long)]
        message: Option<String>,

        /// Skip configured hooks for this save.
        #[arg(long)]
        no_hooks: bool,

        /// Approve the displayed save scope without prompting.
        #[arg(short, long)]
        yes: bool,
    },

    /// Save a version and update VERSION (alias for save).
    Snap {
        /// Version tag (e.g. "1.0.0", "v2.1.3").
        #[arg(short, long)]
        tag: Option<String>,

        /// Snapshot description / message.
        #[arg(short, long)]
        message: Option<String>,

        /// Skip configured hooks for this snapshot.
        #[arg(long)]
        no_hooks: bool,

        /// Approve the displayed save scope without prompting.
        #[arg(short, long)]
        yes: bool,
    },

    /// List all projects in the external archive library.
    Projects,

    /// List recorded version snapshots (metadata only; does not verify file contents).
    List {
        /// Maximum number of entries to display (<= 0 shows all).
        #[arg(short = 'n', long, default_value = "10")]
        limit: i32,

        /// Filter by description or version ID keyword.
        #[arg(long)]
        search: Option<String>,

        /// Filter versions after this date (YYYY-MM or YYYY-MM-DD).
        #[arg(long)]
        since: Option<String>,

        /// Filter versions before this date (YYYY-MM or YYYY-MM-DD).
        #[arg(long)]
        until: Option<String>,

        /// Scan ZIP manifests and rebuild the external index.
        #[arg(long)]
        rescan: bool,

        /// Read a specific project archive folder without the original project.
        #[arg(long)]
        store: Option<std::path::PathBuf>,
    },

    /// Restore a version or standalone ZIP into a new/empty directory.
    Restore {
        /// Version ID to restore.
        #[arg(required_unless_present = "archive", conflicts_with = "archive")]
        version_id: Option<String>,

        /// Restore a self-contained ZIP without any project metadata.
        #[arg(long)]
        archive: Option<std::path::PathBuf>,

        /// Restore to a new or empty directory (default: creates a sibling).
        #[arg(long = "dir")]
        target_dir: Option<String>,
    },

    /// View the current project status.
    Status,

    /// Delete a specific version.
    Delete {
        /// Version ID to delete.
        version_id: String,

        /// Skip confirmation prompt.
        #[arg(short, long)]
        yes: bool,
    },

    /// Batch clean historical versions.
    Clean {
        /// Keep only the most recent N versions.
        #[arg(long)]
        keep: Option<i32>,

        /// Delete versions before this date (YYYY-MM or YYYY-MM-DD).
        #[arg(long)]
        before: Option<String>,

        /// Skip confirmation prompt.
        #[arg(short, long)]
        yes: bool,
    },

    /// Show details of a specific version.
    Show {
        /// Version tag or index to display.
        version: String,
    },

    /// Compare two versions.
    Diff {
        /// First version for comparison (optional: defaults to last two).
        version_a: Option<String>,
        /// Second version for comparison.
        version_b: Option<String>,
    },

    /// Manage vv configuration.
    Config {
        #[command(subcommand)]
        action: Option<ConfigAction>,

        /// Show current configuration.
        #[arg(long)]
        show: bool,

        /// List AI profiles.
        #[arg(long = "list", short = 'l')]
        list_profiles: bool,

        /// Run AI setup wizard.
        #[arg(long)]
        ai: bool,

        /// Target AI profile to edit.
        #[arg(long)]
        ai_profile: Option<String>,

        /// Switch to a different AI profile.
        #[arg(long)]
        ai_use: Option<String>,

        /// Create a new AI profile.
        #[arg(long)]
        ai_new: bool,

        /// Set AI provider.
        #[arg(long)]
        ai_provider: Option<String>,

        /// Set AI model.
        #[arg(long)]
        ai_model: Option<String>,

        /// Set AI API key.
        #[arg(long)]
        ai_key: Option<String>,

        /// Set AI base URL.
        #[arg(long)]
        ai_base_url: Option<String>,
    },

    /// View or switch the interface language.
    Lang {
        /// Language code to switch to (e.g. "en", "zh-CN").
        language: Option<String>,

        /// List supported languages.
        #[arg(long = "list")]
        list_languages: bool,
    },

    /// Ask the AI a question.
    Ask {
        /// The question to ask.
        #[arg(num_args = 1..)]
        question: Vec<String>,

        /// Copy the answer to clipboard.
        #[arg(long = "copy")]
        copy_answer: bool,
    },

    /// Manage shell hooks.
    Hook {
        #[command(subcommand)]
        action: HookAction,
    },

    /// View and manage backup locations.
    Backup {
        #[command(subcommand)]
        action: Option<BackupAction>,
    },
}

/// Subcommands for `vv config`.
#[derive(Subcommand, Debug)]
pub enum ConfigAction {
    /// Show current configuration.
    Show,
    /// Set a configuration value.
    Set {
        /// Configuration key.
        key: String,
        /// Configuration value.
        value: String,
    },
}

/// Subcommands for `vv hook`.
#[derive(Subcommand, Debug)]
pub enum HookAction {
    /// Display configured hooks.
    List,
    /// Append a hook command to an event.
    Add {
        /// Event name: after-save or after-restore.
        event: String,
        /// Shell command to run.
        #[arg(num_args = 1.., trailing_var_arg = true)]
        cmd: Vec<String>,
    },
    /// Remove a hook command by 1-based index.
    Remove {
        /// Event name: after-save or after-restore.
        event: String,
        /// 1-based hook index.
        index: usize,
    },
    /// Run configured hooks for the latest version metadata.
    Run {
        /// Event name: after-save or after-restore.
        event: String,
    },
}

/// Subcommands for `vv backup`.
#[derive(Subcommand, Debug)]
pub enum BackupAction {
    /// Show backup strategy and paths.
    Show,

    /// Set the global default local backup directory.
    SetLocal {
        /// Path to set as local backup root.
        path: String,
    },

    /// Set the cloud root directory for the current project.
    SetCloud {
        /// Cloud root path.
        path: String,
    },

    /// List managed and auto-detected cloud paths.
    CloudList,

    /// Interactively select a detected cloud drive.
    CloudSelect,

    /// Switch the active cloud from the managed list.
    CloudUse {
        /// Index or path prefix to match.
        target: String,
    },

    /// Remove a cloud path from the managed list.
    CloudRemove {
        /// Index or path prefix to match.
        target: String,
    },
}
