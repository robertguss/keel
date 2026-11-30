use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum TwinError {
    #[error("{message}")]
    Config { message: String, hint: String },

    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("database error: {detail}")]
    Database { detail: String },

    #[error(transparent)]
    Graph(#[from] keel_graph::GraphError),

    #[error("masking error: {0}")]
    Mask(String),

    #[error("around target not found: {table}.{column}={value}")]
    TargetNotFound {
        table: String,
        column: String,
        value: String,
    },
}

impl TwinError {
    pub fn config(message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self::Config {
            message: message.into(),
            hint: hint.into(),
        }
    }

    pub fn db(detail: impl Into<String>) -> Self {
        Self::Database {
            detail: detail.into(),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Config { .. } => "E_CONFIG",
            Self::Io { .. } => "E_IO",
            Self::Database { .. } => "E_DB",
            Self::Graph(_) => "E_GRAPH",
            Self::Mask(_) => "E_MASK",
            Self::TargetNotFound { .. } => "E_NOT_FOUND",
        }
    }

    pub fn hint(&self) -> Option<&str> {
        match self {
            Self::Config { hint, .. } if !hint.is_empty() => Some(hint.as_str()),
            Self::TargetNotFound { .. } => {
                Some("Verify the table, column, and value exist in the source database.")
            }
            _ => None,
        }
    }
}
