use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LitekeelError {
    #[error("I/O error: {message}")]
    Io { message: String, fix_hint: String },

    #[error("SQLite error: {message}")]
    Sqlite { message: String, fix_hint: String },

    #[error("Input parse error: {message}")]
    Input { message: String, fix_hint: String },

    #[error("Configuration error: {message}")]
    Config { message: String, fix_hint: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct ErrorEnvelope {
    pub ok: bool,
    pub code: &'static str,
    pub message: String,
    pub fix_hint: String,
    pub retryable: bool,
}

impl LitekeelError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io { .. } => "E_IO",
            Self::Sqlite { .. } => "E_SQLITE",
            Self::Input { .. } => "E_INPUT",
            Self::Config { .. } => "E_CONFIG",
        }
    }

    pub fn fix_hint(&self) -> &str {
        match self {
            Self::Io { fix_hint, .. }
            | Self::Sqlite { fix_hint, .. }
            | Self::Input { fix_hint, .. }
            | Self::Config { fix_hint, .. } => fix_hint,
        }
    }

    pub fn to_envelope(&self) -> ErrorEnvelope {
        ErrorEnvelope {
            ok: false,
            code: self.code(),
            message: self.to_string(),
            fix_hint: self.fix_hint().to_string(),
            retryable: false,
        }
    }

    pub fn io(err: impl std::fmt::Display, path: &str) -> Self {
        Self::Io {
            message: format!("{path}: {err}"),
            fix_hint: format!("Verify `{path}` exists and is readable/writable."),
        }
    }

    pub fn sqlite(err: impl std::fmt::Display, fix_hint: impl Into<String>) -> Self {
        Self::Sqlite {
            message: err.to_string(),
            fix_hint: fix_hint.into(),
        }
    }

    pub fn input(message: impl Into<String>, fix_hint: impl Into<String>) -> Self {
        Self::Input {
            message: message.into(),
            fix_hint: fix_hint.into(),
        }
    }

    pub fn config(message: impl Into<String>, fix_hint: impl Into<String>) -> Self {
        Self::Config {
            message: message.into(),
            fix_hint: fix_hint.into(),
        }
    }
}

pub type Result<T> = std::result::Result<T, LitekeelError>;
