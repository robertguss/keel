use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("I/O error at {}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid config at {}: {detail}", path.display())]
    Config { path: PathBuf, detail: String },
    #[error("no database URL supplied and no keel project config found")]
    MissingDb,
}
