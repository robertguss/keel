use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceBinding {
    pub alias: Option<String>,
    pub spec: String,
}

#[derive(Debug, Clone)]
pub struct QueryOptions {
    pub sources: Vec<SourceBinding>,
    pub sql: String,
    pub max_rows: Option<usize>,
    pub timeout_secs: u64,
}

impl QueryOptions {
    pub fn new(sql: impl Into<String>) -> Self {
        Self {
            sources: Vec::new(),
            sql: sql.into(),
            max_rows: None,
            timeout_secs: 30,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadedTableMeta {
    pub table: String,
    pub source: String,
    pub row_count: usize,
    pub columns: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryResult {
    pub ok: bool,
    pub columns: Vec<String>,
    pub row_count: usize,
    pub truncated: bool,
    pub elapsed_ms: u128,
    pub sources: Vec<LoadedTableMeta>,
    pub rows: Vec<serde_json::Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnExploreStats {
    pub name: String,
    pub data_type: String,
    pub null_count: usize,
    pub distinct_count: usize,
    pub min_value: Option<String>,
    pub max_value: Option<String>,
    pub top_values: Vec<(String, usize)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableExploreSnapshot {
    pub table: String,
    pub source: String,
    pub row_count: usize,
    pub columns: Vec<ColumnExploreStats>,
    pub sample_rows: Vec<serde_json::Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExploreSnapshot {
    pub ok: bool,
    pub tables: Vec<TableExploreSnapshot>,
}
