use crate::error::GraphError;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const GRAPH_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NormalizationTransform {
    StripLeadingZeros,
    LowercaseTrim,
    Custom(String),
}

impl NormalizationTransform {
    pub fn from_mapkeel(raw: &str) -> Self {
        match raw {
            "strip_leading_zeros" => Self::StripLeadingZeros,
            "lowercase_trim" => Self::LowercaseTrim,
            other => Self::Custom(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::StripLeadingZeros => "strip_leading_zeros",
            Self::LowercaseTrim => "lowercase_trim",
            Self::Custom(value) => value.as_str(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphInferredEdge {
    pub from_schema: String,
    pub from_table: String,
    pub from_column: String,
    pub to_schema: String,
    pub to_table: String,
    pub to_column: String,
    pub match_pct: f64,
    pub overlap_distinct: usize,
    pub cardinality: String,
    pub confidence: String,
    pub normalization: Option<NormalizationTransform>,
    pub sql_join_hint: String,
}

impl From<mapkeel::model::InferredEdge> for GraphInferredEdge {
    fn from(edge: mapkeel::model::InferredEdge) -> Self {
        Self {
            from_schema: edge.from_schema,
            from_table: edge.from_table,
            from_column: edge.from_column,
            to_schema: edge.to_schema,
            to_table: edge.to_table,
            to_column: edge.to_column,
            match_pct: edge.match_pct,
            overlap_distinct: edge.overlap_distinct,
            cardinality: edge.cardinality,
            confidence: edge.confidence,
            normalization: edge
                .needs_normalization
                .as_deref()
                .map(NormalizationTransform::from_mapkeel),
            sql_join_hint: edge.sql_join_hint,
        }
    }
}

impl From<&GraphInferredEdge> for mapkeel::model::InferredEdge {
    fn from(edge: &GraphInferredEdge) -> Self {
        Self {
            from_schema: edge.from_schema.clone(),
            from_table: edge.from_table.clone(),
            from_column: edge.from_column.clone(),
            to_schema: edge.to_schema.clone(),
            to_table: edge.to_table.clone(),
            to_column: edge.to_column.clone(),
            match_pct: edge.match_pct,
            overlap_distinct: edge.overlap_distinct,
            cardinality: edge.cardinality.clone(),
            confidence: edge.confidence.clone(),
            needs_normalization: edge
                .normalization
                .as_ref()
                .map(|normalization| normalization.as_str().to_string()),
            sql_join_hint: edge.sql_join_hint.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphPiiColumn {
    pub table: String,
    pub column: String,
    pub pii_type: String,
    pub strategy: String,
    pub confidence: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GraphArtifacts {
    pub contracts: Vec<String>,
    pub rules: Vec<String>,
    pub sql_files: Vec<String>,
    pub feature_specs: Vec<String>,
    pub pipelines: Vec<String>,
    pub drift_baselines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataGraph {
    pub schema_version: u32,
    pub generated_at: String,
    pub source_fingerprint: String,
    pub database: String,
    pub engine: String,
    pub schemas: Vec<mapkeel::model::SchemaSummary>,
    pub tables: Vec<mapkeel::model::TableInfo>,
    pub declared_fks: Vec<mapkeel::model::ForeignKeyEdge>,
    pub inferred_fks: Vec<GraphInferredEdge>,
    pub pii_columns: Vec<GraphPiiColumn>,
    pub anomalies: Vec<mapkeel::model::SchemaAnomaly>,
    pub artifacts: GraphArtifacts,
}

impl DataGraph {
    pub fn load(path: &Path) -> Result<Self, GraphError> {
        let raw = std::fs::read_to_string(path).map_err(|source| GraphError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        serde_json::from_str(&raw).map_err(|error| GraphError::Json {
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
        let rendered = serde_json::to_string_pretty(self).map_err(|error| GraphError::Json {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
        std::fs::write(path, rendered).map_err(|source| GraphError::Io {
            path: path.to_path_buf(),
            source,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphVerifyReport {
    pub ok: bool,
    pub fingerprint_changed: bool,
    pub breaking_change_count: usize,
    pub non_breaking_change_count: usize,
    pub added_tables: Vec<String>,
    pub removed_tables: Vec<String>,
    pub changed_tables: Vec<String>,
    pub new_pii_columns: Vec<String>,
    pub removed_pii_columns: Vec<String>,
    pub new_inferred_edges: usize,
    pub removed_inferred_edges: usize,
    pub diff: mapkeel::diff::SchemaDiffReport,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NormalizationWarning {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
    pub normalization: NormalizationTransform,
    pub message: String,
    pub fix_hint: String,
}
