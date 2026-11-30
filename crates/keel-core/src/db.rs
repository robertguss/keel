use crate::error::CoreError;
use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbKind {
    Postgres,
    Sqlite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbSource {
    Explicit,
    Env,
    ProjectConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDb {
    pub url: String,
    pub kind: DbKind,
    pub source: DbSource,
}

#[derive(Debug, Deserialize)]
struct ProjectConfig {
    database: DatabaseConfig,
}

#[derive(Debug, Deserialize)]
struct DatabaseConfig {
    url: String,
}

pub fn classify_db_url(url: &str) -> DbKind {
    if url.starts_with("postgres://")
        || url.starts_with("postgresql://")
        || url.starts_with("pg://")
    {
        DbKind::Postgres
    } else {
        DbKind::Sqlite
    }
}

pub fn resolve_db(
    explicit: Option<&str>,
    env_url: Option<&str>,
    cwd: &Path,
) -> Result<ResolvedDb, CoreError> {
    if let Some(url) = explicit.filter(|value| !value.trim().is_empty()) {
        return Ok(ResolvedDb {
            url: url.to_string(),
            kind: classify_db_url(url),
            source: DbSource::Explicit,
        });
    }
    if let Some(url) = env_url.filter(|value| !value.trim().is_empty()) {
        return Ok(ResolvedDb {
            url: url.to_string(),
            kind: classify_db_url(url),
            source: DbSource::Env,
        });
    }

    for directory in cwd.ancestors() {
        for config_path in [
            directory.join(".keel").join("keel.toml"),
            directory.join("keel.toml"),
        ] {
            if config_path.is_file() {
                let url = read_config_url(&config_path)?;
                return Ok(ResolvedDb {
                    kind: classify_db_url(&url),
                    url,
                    source: DbSource::ProjectConfig,
                });
            }
        }
    }
    Err(CoreError::MissingDb)
}

fn read_config_url(path: &Path) -> Result<String, CoreError> {
    let text = std::fs::read_to_string(path).map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let config: ProjectConfig = toml::from_str(&text).map_err(|error| CoreError::Config {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    if config.database.url.trim().is_empty() {
        return Err(CoreError::Config {
            path: path.to_path_buf(),
            detail: "[database] url must not be empty".to_string(),
        });
    }
    Ok(config.database.url)
}

#[cfg(test)]
mod tests {
    use super::{DbKind, DbSource, classify_db_url, resolve_db};

    #[test]
    fn classifies_postgres_aliases_and_defaults_to_sqlite() {
        assert_eq!(classify_db_url("postgres://host/db"), DbKind::Postgres);
        assert_eq!(classify_db_url("postgresql://host/db"), DbKind::Postgres);
        assert_eq!(classify_db_url("pg://host/db"), DbKind::Postgres);
        assert_eq!(classify_db_url("sqlite:///tmp.db"), DbKind::Sqlite);
    }

    #[test]
    fn explicit_and_env_precede_project_config() {
        let temp = tempfile::tempdir();
        assert!(temp.is_ok());
        let Some(temp) = temp.ok() else { return };
        let keel_dir = temp.path().join(".keel");
        assert!(std::fs::create_dir_all(&keel_dir).is_ok());
        assert!(
            std::fs::write(
                keel_dir.join("keel.toml"),
                "[database]\nurl = \"sqlite:///config.db\"\n",
            )
            .is_ok()
        );

        let explicit = resolve_db(
            Some("postgres://explicit/db"),
            Some("sqlite:///env.db"),
            temp.path(),
        );
        assert!(explicit.is_ok());
        if let Ok(resolved) = explicit {
            assert_eq!(resolved.source, DbSource::Explicit);
            assert_eq!(resolved.kind, DbKind::Postgres);
        }

        let env = resolve_db(None, Some("sqlite:///env.db"), temp.path());
        assert!(env.is_ok());
        if let Ok(resolved) = env {
            assert_eq!(resolved.source, DbSource::Env);
            assert_eq!(resolved.url, "sqlite:///env.db");
        }
    }

    #[test]
    fn walks_upward_for_project_config() {
        let temp = tempfile::tempdir();
        assert!(temp.is_ok());
        let Some(temp) = temp.ok() else { return };
        let nested = temp.path().join("a").join("b");
        assert!(std::fs::create_dir_all(&nested).is_ok());
        assert!(
            std::fs::write(
                temp.path().join("keel.toml"),
                "[database]\nurl = \"sqlite:///project.db\"\n",
            )
            .is_ok()
        );
        let resolved = resolve_db(None, None, &nested);
        assert!(resolved.is_ok());
        if let Ok(resolved) = resolved {
            assert_eq!(resolved.source, DbSource::ProjectConfig);
            assert_eq!(resolved.url, "sqlite:///project.db");
            assert_eq!(resolved.kind, DbKind::Sqlite);
        }
    }

    #[test]
    fn missing_config_is_missing_db() {
        let temp = tempfile::tempdir();
        assert!(temp.is_ok());
        let Some(temp) = temp.ok() else { return };
        assert!(resolve_db(None, None, temp.path()).is_err());
    }
}
