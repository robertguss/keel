use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum FuzzError {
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

    #[error("SQL parse error: {detail}")]
    Parse { detail: String },

    #[error(transparent)]
    Twin(#[from] keel_twin::TwinError),
}

impl FuzzError {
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
            Self::Parse { .. } => "E_PARSE",
            Self::Twin(err) => err.code(),
        }
    }
}
