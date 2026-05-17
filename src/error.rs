//! Error types for vv.

use thiserror::Error;

/// Domain-specific errors for vv operations.
#[derive(Error, Debug)]
#[allow(dead_code)]
pub enum VvError {
    #[error("Project not initialized. Run 'vv init' first.")]
    NotInitialized,

    #[error("Version '{0}' not found")]
    VersionNotFound(String),

    #[error("Snapshot directory not accessible: {0}")]
    SnapshotDirError(String),

    #[error("Invalid version tag format: {0}")]
    InvalidTag(String),

    #[error("Configuration error: {0}")]
    ConfigError(String),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Other(#[from] anyhow::Error),
}
