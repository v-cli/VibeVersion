use thiserror::Error;

pub(crate) type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ErrorCode {
    UpdateUnavailable,
    UpdateCheckFailed,
    DependencyMissing,
    FeatureUnavailable,
    ManagedUpdateRefused,
}

impl ErrorCode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::UpdateUnavailable => "UPDATE_UNAVAILABLE",
            Self::UpdateCheckFailed => "UPDATE_CHECK_FAILED",
            Self::DependencyMissing => "DEPENDENCY_MISSING",
            Self::FeatureUnavailable => "FEATURE_UNAVAILABLE",
            Self::ManagedUpdateRefused => "MANAGED_UPDATE_REFUSED",
        }
    }
}

#[derive(Debug, Error)]
#[error("{message}")]
pub(crate) struct Error {
    pub(crate) code: ErrorCode,
    pub(crate) message: String,
    pub(crate) retryable: bool,
}

impl Error {
    pub(crate) fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: code == ErrorCode::UpdateUnavailable,
        }
    }

    pub(crate) fn io(action: &str, error: &std::io::Error) -> Self {
        Self::new(
            ErrorCode::ManagedUpdateRefused,
            format!("{action}: {error}"),
        )
    }
}
