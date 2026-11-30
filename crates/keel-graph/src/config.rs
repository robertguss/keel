use crate::error::GraphError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

fn default_timeout_secs() -> u64 {
    30
}

fn default_true() -> bool {
    true
}

fn default_min_coverage() -> f64 {
    60.0
}

fn default_sample_limit() -> usize {
    5000
}

fn default_pii_sample_rows() -> usize {
    1000
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProjectMeta {
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseSection {
    pub url: String,
    #[serde(default)]
    pub include_schemas: Vec<String>,
    #[serde(default)]
    pub exclude_schemas: Vec<String>,
    #[serde(default)]
    pub include_views: bool,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryConfig {
    #[serde(default = "default_true")]
    pub discover_fks: bool,
    #[serde(default = "default_min_coverage")]
    pub min_coverage: f64,
    #[serde(default = "default_sample_limit")]
    pub sample_limit: usize,
    #[serde(default = "default_true")]
    pub scan_pii: bool,
    #[serde(default = "default_pii_sample_rows")]
    pub pii_sample_rows: usize,
}

impl Default for DiscoveryConfig {
    fn default() -> Self {
        Self {
            discover_fks: true,
            min_coverage: default_min_coverage(),
            sample_limit: default_sample_limit(),
            scan_pii: true,
            pii_sample_rows: default_pii_sample_rows(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProjectPaths {
    #[serde(default)]
    pub contracts: Option<String>,
    #[serde(default)]
    pub rules: Option<String>,
    #[serde(default)]
    pub sql: Option<String>,
    #[serde(default)]
    pub features: Option<String>,
    #[serde(default)]
    pub pipelines: Option<String>,
    #[serde(default)]
    pub baselines: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectConfig {
    #[serde(default)]
    pub project: ProjectMeta,
    pub database: DatabaseSection,
    #[serde(default)]
    pub discovery: DiscoveryConfig,
    #[serde(default)]
    pub paths: ProjectPaths,
}

impl ProjectConfig {
    pub fn load(path: &Path) -> Result<Self, GraphError> {
        let raw = std::fs::read_to_string(path).map_err(|source| GraphError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        toml::from_str(&raw).map_err(|error| GraphError::Config {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })
    }

    pub fn save(&self, path: &Path) -> Result<(), GraphError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| GraphError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let rendered = toml::to_string_pretty(self).map_err(|error| GraphError::Config {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
        std::fs::write(path, rendered).map_err(|source| GraphError::Io {
            path: path.to_path_buf(),
            source,
        })
    }
}

pub fn keel_dir(root: &Path) -> PathBuf {
    root.join(".keel")
}

pub fn config_path(root: &Path) -> PathBuf {
    keel_dir(root).join("keel.toml")
}

pub fn graph_path(root: &Path) -> PathBuf {
    keel_dir(root).join("graph.json")
}

pub fn mask_config_path(root: &Path) -> PathBuf {
    keel_dir(root).join("mask.toml")
}

pub fn rules_path(root: &Path) -> PathBuf {
    keel_dir(root).join("rules.toml")
}

pub fn find_project_root(cwd: &Path) -> Option<PathBuf> {
    cwd.ancestors()
        .find(|ancestor| {
            config_path(ancestor).is_file()
                || graph_path(ancestor).is_file()
                || ancestor.join("keel.toml").is_file()
        })
        .map(Path::to_path_buf)
}
