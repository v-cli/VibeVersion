//! CLI argument definitions for vv.
//!
//! Full command tree matching the Python reference implementation:
//! - init, save/snap, list, restore, status, delete, clean, diff, config, lang, ask
//! - backup (show, set-local, set-cloud, cloud-list, cloud-select, cloud-use, cloud-remove)

use clap::{Parser, Subcommand};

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
    #[command(subcommand)]
    pub command: Option<Command>,

    /// Catch-all for smart fallback to `ask` when no subcommand matches.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
    pub fallback_args: Vec<String>,
}

/// Available subcommands.
#[derive(Subcommand, Debug)]
pub enum Command {
    /// Initialize vv in the current project.
    Init {
        /// Specify cloud sync directory path.
        #[arg(long)]
        cloud: Option<String>,

        /// Specify local backup directory path.
        #[arg(long)]
        local: Option<String>,
    },

    /// Save the current project as a new version (alias: snap).
    Save {
        /// Version tag (e.g. "1.0.0", "v2.1.3").
        #[arg(short, long)]
        tag: Option<String>,

        /// Snapshot description / message.
        #[arg(short, long)]
        message: Option<String>,
    },

    /// Record a version snapshot (alias for save).
    Snap {
        /// Version tag (e.g. "1.0.0", "v2.1.3").
        #[arg(short, long)]
        tag: Option<String>,

        /// Snapshot description / message.
        #[arg(short, long)]
        message: Option<String>,
    },

    /// List recorded version snapshots.
    List {
        /// Maximum number of entries to display (<= 0 shows all).
        #[arg(short = 'n', long, default_value = "20")]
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
    },

    /// Restore files from a specific version.
    Restore {
        /// Version ID to restore.
        version_id: String,

        /// Restore to a specific directory (default: creates a new directory).
        #[arg(long = "dir")]
        target_dir: Option<String>,

        /// Clean the target directory before restoring.
        #[arg(long)]
        clean: bool,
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
