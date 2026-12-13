use thiserror::Error;

pub type Result<T, E = SummError> = std::result::Result<T, E>;

/// Error type shared across the SUMM backend.
#[derive(Debug, Error)]
pub enum SummError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("storage error: {0}")]
    Storage(String),
    #[error("storage is not accessible: {0}")]
    StorageUnavailable(String),
    #[error("invalid path: {0}")]
    InvalidPath(String),
    #[error("archive error: {0}")]
    Archive(String),
    #[error("unsafe archive rejected: {0}")]
    UnsafeArchive(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("HTTP {status}: {message}")]
    Http { status: u16, message: String },
    #[error("database error: {0}")]
    Database(String),
    #[error("manifest error: {0}")]
    Manifest(String),
    #[error("compatibility error: {0}")]
    Compatibility(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("operation cancelled")]
    Cancelled,
    #[error("integrity check failed: {0}")]
    Integrity(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Other(String),
}

impl SummError {
    /// Stable machine-readable category, used by frontends and diagnostics.
    pub fn kind(&self) -> &'static str {
        match self {
            SummError::Io(_) => "io",
            SummError::Storage(_) => "storage",
            SummError::StorageUnavailable(_) => "storage_unavailable",
            SummError::InvalidPath(_) => "invalid_path",
            SummError::Archive(_) => "archive",
            SummError::UnsafeArchive(_) => "unsafe_archive",
            SummError::Network(_) => "network",
            SummError::Http { .. } => "http",
            SummError::Database(_) => "database",
            SummError::Manifest(_) => "manifest",
            SummError::Compatibility(_) => "compatibility",
            SummError::Conflict(_) => "conflict",
            SummError::NotFound(_) => "not_found",
            SummError::Cancelled => "cancelled",
            SummError::Integrity(_) => "integrity",
            SummError::InvalidInput(_) => "invalid_input",
            SummError::Unsupported(_) => "unsupported",
            SummError::Json(_) => "json",
            SummError::Other(_) => "other",
        }
    }

    pub fn other(msg: impl Into<String>) -> Self {
        SummError::Other(msg.into())
    }

    /// Whether retrying the same operation could plausibly succeed.
    pub fn is_transient(&self) -> bool {
        match self {
            SummError::Network(_) => true,
            SummError::Http { status, .. } => *status == 429 || *status >= 500,
            SummError::Io(e) => matches!(
                e.kind(),
                std::io::ErrorKind::Interrupted
                    | std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
            ),
            _ => false,
        }
    }
}
