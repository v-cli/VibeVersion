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
mod hooks;
mod i18n;
mod managed;
mod snapshot;
mod update;
mod update_error;
mod version_file;

use anyhow::Result;
use clap::Parser;
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

const TOOL_VERSION: &str = env!("CARGO_PKG_VERSION");

#[tokio::main]
pub async fn main_entry() -> Result<()> {
    // Parse CLI arguments with preprocessing for the list subcommand
    let mut raw_args: Vec<String> = std::env::args().collect();
    if raw_args.get(1).map(|s| s.as_str()) == Some("list") {
        let mut new_args = Vec::new();
        new_args.push(raw_args[0].clone());
        new_args.push(raw_args[1].clone());

        for arg in raw_args.into_iter().skip(2) {
            let mut chars = arg.chars();
            let mut dash_count = 0;
            while let Some(c) = chars.clone().next() {
                if c == '-' || c == '—' || c == '–' {
                    chars.next();
                    dash_count += 1;
                } else {
                    break;
                }
            }
            if dash_count > 0 {
                let remaining: String = chars.collect();
                if !remaining.is_empty() {
                    if remaining.chars().all(|c| c.is_ascii_digit()) {
                        new_args.push("-n".to_string());
                        new_args.push(remaining);
                        continue;
                    } else if remaining.eq_ignore_ascii_case("all") {
                        new_args.push("-n".to_string());
                        new_args.push("0".to_string());
                        continue;
                    }
                }
            }
            new_args.push(arg);
        }
        raw_args = new_args;
    }

    let args = cli::Cli::parse_from(raw_args);

    if matches!(args.command, Some(cli::Command::Capabilities)) {
        return print_capabilities(args.request_id.as_deref());
    }

    if let Some(cli::Command::Update(update)) = &args.command {
        return run_update(update, args.json, args.request_id.as_deref());
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("vv=info".parse().unwrap()),
        )
        .init();

    if args.non_interactive
        && matches!(
            &args.command,
            Some(cli::Command::Save { yes: false, .. } | cli::Command::Snap { yes: false, .. })
        )
    {
        anyhow::bail!("Non-interactive saves require explicit --yes approval");
    }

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

fn run_update(args: &cli::UpdateArgs, machine: bool, request_id: Option<&str>) -> Result<()> {
    if args.check {
        print_update(update::check(), machine, request_id)
    } else {
        print_update(managed::execute(args), machine, request_id)
    }
}

fn print_update(
    result: update_error::Result<impl serde::Serialize>,
    machine: bool,
    request_id: Option<&str>,
) -> Result<()> {
    match result {
        Ok(data) if machine => print_protocol_result(request_id, serde_json::to_value(data)?),
        Ok(data) => {
            println!("{}", serde_json::to_string_pretty(&data)?);
            Ok(())
        }
        Err(error) if machine => {
            print_envelope(
                request_id,
                Value::Null,
                json!({
                    "code": error.code.as_str(), "message": error.message,
                    "retryable": error.retryable, "details": {}
                }),
            )?;
            std::process::exit(1);
        }
        Err(error) => Err(error.into()),
    }
}

fn print_capabilities(request_id: Option<&str>) -> Result<()> {
    let schema = |properties: Value, required: Vec<&str>| {
        json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false
        })
    };
    let command = |name: &str, read_only: bool, supports_dry_run: bool, arguments_schema: Value| {
        json!({
            "name": name,
            "readOnly": read_only,
            "supportsDryRun": supports_dry_run,
            "supportsStream": false,
            "supportsCancel": false,
            "argumentsSchema": arguments_schema,
            "riskLevel": if read_only { "low" } else { "high" },
            "requiresProject": name != "capabilities",
            "requiresNetwork": false,
            "requiresIdentity": false
        })
    };
    let data = json!({
        "protocolVersion": "1.0",
        "tool": "vv",
        "toolVersion": TOOL_VERSION,
        "commands": [
            command("status", true, false, schema(json!({}), vec![])),
            command("list", true, false, schema(json!({
                "limit": {"type": "integer"},
                "search": {"type": "string"},
                "since": {"type": "string"},
                "until": {"type": "string"}
            }), vec![])),
            command("show", true, false, schema(json!({
                "version": {"type": "string"}
            }), vec!["version"])),
            command("diff", true, false, schema(json!({
                "versionA": {"type": "string"},
                "versionB": {"type": "string"}
            }), vec![]))
        ],
        "dependencies": [],
        "releaseManagement": {
            "readOnlyCheck": "update --check",
            "checkRequiresNetwork": true,
            "requiresProject": false,
            "requiresIdentity": false,
            "networkByDefault": false
        },
        "storage": {
            "format": "self-contained-zip",
            "manifestSchemaVersion": 2,
            "authoritative": "externalArchives",
            "defaultRoot": "systemDocuments/VibeVersions",
            "index": "rebuildableCache",
            "projectLocalHistory": false,
            "standaloneRestore": true,
            "restoreExistingTarget": "emptyOnly",
            "legacyFormatsSupported": false
        },
        "minimumGuiVersion": "0.1.0"
    });
    print_protocol_result(request_id, data)
}

fn print_protocol_result(request_id: Option<&str>, data: Value) -> Result<()> {
    print_envelope(request_id, data, Value::Null)
}

fn print_envelope(request_id: Option<&str>, data: Value, error: Value) -> Result<()> {
    let generated_id = format!(
        "vv-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    println!(
        "{}",
        serde_json::to_string(&json!({
            "protocolVersion": "1.0",
            "tool": "vv",
            "toolVersion": TOOL_VERSION,
            "requestId": request_id.unwrap_or(&generated_id),
            "ok": error.is_null(),
            "data": data,
            "warnings": [],
            "error": error
        }))?
    );
    Ok(())
}
