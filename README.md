# VibeVersion (vv / vibeversion)

Zero-friction version management for any project — snapshot, compare, and track file changes without the overhead of a full VCS.

## Features

- **Version snapshots**: Record the state of your project at any point with `vv snap`
- **File hashing**: Blake2b-128 content-addressed file tracking
- **ZIP archiving**: Compressed snapshot archives with per-file integrity verification
- **Diff comparison**: Compare any two snapshots to see added/modified/removed files
- **`.vibeignore` support**: Unified ignore rules shared across the Vibe ecosystem
- **Configuration**: Project-level and global TOML configuration via `vibe-core`

## Quick Start

```bash
# Initialize vv in your project
vv init

# Record a snapshot
vv snap --tag v1.0.0 --message "Initial release"

# List recorded snapshots
vv list

# Show snapshot details
vv show v1.0.0

# Compare two versions
vv diff v1.0.0 v1.1.0

# Manage configuration
vv config show
vv config set snapshot_dir .vibe/vv/snapshots
```

`vibeversion` is also installed as the long, collision-resistant command name and supports the same subcommands as `vv`.

## Architecture

VibeVersion is part of the **Vibe Ecosystem** and shares core infrastructure with other tools via [`vibe-core`](https://github.com/v-cli/vibe-core):

| Shared Module | Purpose |
|---|---|
| `vibe_core::ui` | Unified terminal UI (CliUi, spinner, panels, tables) |
| `vibe_core::config` | Configuration management (ConfigManager, paths) |
| `vibe_core::ignore` | `.vibeignore` rule engine with globset matching |

## Configuration

### Project-level

```
.vibe/vv/config.toml      # Per-project snapshot settings
.vibe/vv/versions.json     # Snapshot history
.vibe/vv/snapshots/        # ZIP snapshot archives
```

### Global

```
~/.config/vibe/vv.toml     # Global vv settings
```

### Environment Variables

| Variable | Purpose |
|---|---|
| `VV_UI_EMOJI` | Enable/disable emoji (1/0) |
| `VV_UI_COLOR` | Enable/disable color (1/0) |
| `VIBE_UI_EMOJI` | Global emoji toggle (lower priority) |
| `VIBE_UI_COLOR` | Global color toggle (lower priority) |

## Installation & Updating

To install or update `vv` locally, you can use Cargo. Because the `vibe-core` dependency might only be available locally during early development, the `Cargo.toml` is configured to use the local path by default.

```bash
# Compile and install (or force update) the `vv` and `vibeversion` commands globally
cargo install --path . --force
```

## Local vs. Remote `vibe-core` Configuration

Rust's `cargo install` command ignores local patch files like `.cargo/config.toml` by design. Furthermore, `Cargo.toml` does not allow specifying both a `git` and `path` source simultaneously.

The dependency is therefore managed directly in `Cargo.toml`:

**Option 1: local path (current default for local development)**
While `vibe-core` is developed as a sibling repository, `Cargo.toml` points to the relative path:
```toml
[dependencies]
vibe-core = { path = "../vibe-core" }
```
This keeps `cargo install --path . --force` working for local builds.

**Option 2: remote GitHub tag (for published releases or remote builds)**
After `vibe-core` is pushed and tagged, update `Cargo.toml` to use the remote Git tag:
```toml
[dependencies]
vibe-core = { git = "https://github.com/v-cli/vibe-core", tag = "v0.1.0" }
```

## Uninstallation

```bash
# Package name is still `vv`; uninstalling it removes both installed commands.
cargo uninstall vv
```

## Local Development

### Prerequisites

- Rust 1.75+
- Clone `vibe-core` adjacent to this repo

### Setup

```bash
# Clone the unified workspace, then enter this module
git clone <repo-url> _v-cli_
cd _v-cli_/VibeVersion

# vibe-core is resolved from the sibling path declared in Cargo.toml:
# vibe-core = { path = "../vibe-core" }

# Run directly without installing (defaults to the `vibeversion` binary)
cargo run -- init
cargo run -- snap

# Or run a specific binary explicitly
cargo run --bin vv -- init
cargo run --bin vibeversion -- init
```

## License

Licensed under the Apache License, Version 2.0. See [LICENSE](LICENSE).
