//! VibeVersion (vv / vibeversion) - Zero-friction version management for any project.
//!
//! This is the Rust rewrite of the original Python vibe-version tool,
//! fully integrated with the vibe-core ecosystem.

mod ai;
mod backup;
mod cli;
mod commands;
mod config;
mod error;
mod i18n;
mod snapshot;

use anyhow::Result;
use clap::Parser;

#[tokio::main]
pub async fn main_entry() -> Result<()> {
    // Initialize logging
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("vv=info".parse().unwrap()),
        )
        .init();

    // Parse CLI arguments
    let args = cli::Cli::parse();

    // Initialize UI from vibe-core
    let ui = vibe_core::ui::CliUi::new(Some("VV"));

    // Smart fallback: if no command but has args, redirect to `ask`
    if args.command.is_none() {
        if args.fallback_args.is_empty() {
            // No command and no args: show help
            use clap::CommandFactory;
            cli::Cli::command().print_help()?;
            return Ok(());
        }
        // Fallback to ask
        let question = args.fallback_args.join(" ");
        return commands::dispatch(
            cli::Command::Ask {
                question: vec![question],
                copy_answer: false,
            },
            &ui,
        )
        .await;
    }

    // Dispatch to command handler
    commands::dispatch(args.command.unwrap(), &ui).await?;

    Ok(())
}
