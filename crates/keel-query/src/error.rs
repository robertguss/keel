use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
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

    #[error("parse error: {detail}")]
    Parse { detail: String },

    #[error("source error: {detail}")]
    Source { detail: String },
}

impl QueryError {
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

    pub fn source(detail: impl Into<String>) -> Self {
        Self::Source {
            detail: detail.into(),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Config { .. } => "E_CONFIG",
            Self::Io { .. } => "E_IO",
            Self::Database { .. } => "E_DB",
            Self::Parse { .. } => "E_PARSE",
            Self::Source { .. } => "E_SOURCE",
        }
    }
}
