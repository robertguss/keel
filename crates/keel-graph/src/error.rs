use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum GraphError {
    #[error("I/O error at {}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid project config at {}: {detail}", path.display())]
    Config { path: PathBuf, detail: String },
    #[error("invalid graph JSON at {}: {detail}", path.display())]
    Json { path: PathBuf, detail: String },
    #[error("schema introspection failed: {0}")]
    Map(String),
    #[error("PII scan failed: {0}")]
    Mask(String),
    #[error("no keel project initialized; run `keel init <DB_URL>` first")]
    NotInitialized,
    #[error("no database URL provided and none configured in .keel/keel.toml")]
    MissingDb,
}
