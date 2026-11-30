use crate::error::TwinError;
use keel_graph::DataGraph;
use maskkeel::config::MaskConfig;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::str::FromStr;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AroundTarget {
    pub table: String,
    pub column: String,
    pub value: String,
}

impl FromStr for AroundTarget {
    type Err = TwinError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let Some((lhs, value)) = raw.split_once('=') else {
            return Err(TwinError::config(
                format!("Invalid --around target `{raw}`"),
                "Use `<table>.<column>=<value>` (e.g. `--around customers.id=42`).",
            ));
        };
        let Some((table, column)) = lhs.rsplit_once('.') else {
            return Err(TwinError::config(
                format!("Invalid --around target `{raw}`"),
                "Use `<table>.<column>=<value>` (e.g. `--around customers.id=42`).",
            ));
        };
        let table = table.trim();
        let column = column.trim();
        let value = value.trim();
        if table.is_empty() || column.is_empty() || value.is_empty() {
            return Err(TwinError::config(
                format!("Incomplete --around target `{raw}`"),
                "Provide non-empty table, column, and value: `<table>.<column>=<value>`.",
            ));
        }
        Ok(Self {
            table: table.to_string(),
            column: column.to_string(),
            value: value.to_string(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TwinMode {
    Stratified,
    Around,
}

#[derive(Debug, Clone)]
pub struct TwinOptions {
    pub source: String,
    pub output: String,
    pub rows_per_table: Option<usize>,
    pub sample_pct: Option<f64>,
    pub seed: u64,
    pub preserve_edge_cases: bool,
    pub around: Vec<AroundTarget>,
    pub hops: usize,
    pub peers: usize,
    pub lookup_threshold: usize,
    pub include_schemas: Vec<String>,
    pub exclude_schemas: Vec<String>,
    pub mask_config: Option<MaskConfig>,
    pub mask_config_hydrated: bool,
    pub auto_mask: bool,
    pub salt: String,
    pub email_domain: Option<String>,
    pub date_shift_days: Option<i64>,
    pub verify: bool,
    pub receipt_html: Option<PathBuf>,
    pub graph: Option<DataGraph>,
    pub graph_hydrated: bool,
    pub timeout_secs: u64,
}

impl TwinOptions {
    pub fn new(source: impl Into<String>, output: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            output: output.into(),
            rows_per_table: None,
            sample_pct: None,
            seed: 42,
            preserve_edge_cases: true,
            around: Vec::new(),
            hops: 2,
            peers: 5,
            lookup_threshold: 200,
            include_schemas: Vec::new(),
            exclude_schemas: Vec::new(),
            mask_config: None,
            mask_config_hydrated: false,
            auto_mask: true,
            salt: "keel-twin-default-dev-salt".to_string(),
            email_domain: None,
            date_shift_days: None,
            verify: true,
            receipt_html: None,
            graph: None,
            graph_hydrated: false,
            timeout_secs: 30,
        }
    }

    pub fn mode(&self) -> TwinMode {
        if self.around.is_empty() {
            TwinMode::Stratified
        } else {
            TwinMode::Around
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EdgeCaseStats {
    pub null_rows: usize,
    pub numeric_extreme_rows: usize,
    pub rare_category_rows: usize,
    pub text_outlier_rows: usize,
    pub total_edge_case_rows: usize,
}

impl EdgeCaseStats {
    pub fn add(&mut self, other: &Self) {
        self.null_rows += other.null_rows;
        self.numeric_extreme_rows += other.numeric_extreme_rows;
        self.rare_category_rows += other.rare_category_rows;
        self.text_outlier_rows += other.text_outlier_rows;
        self.total_edge_case_rows += other.total_edge_case_rows;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableTwinSummary {
    pub table: String,
    pub source_rows: usize,
    pub twin_rows: usize,
    pub edge_case_rows: usize,
    pub masked_columns: Vec<String>,
    pub propagated_fk_masked_columns: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrphanEdgeCheck {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
    pub inferred: bool,
    pub normalization: Option<String>,
    pub checked_values: usize,
    pub orphan_values: usize,
    pub source_orphan_values: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TwinLeakDetail {
    pub table: String,
    pub column: String,
    pub strategy: String,
    pub leaked_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TwinVerifyReport {
    pub ok: bool,
    pub verified_at: String,
    pub tables_checked: usize,
    pub pii_columns_checked: usize,
    pub pii_leaks_found: usize,
    pub leaks: Vec<TwinLeakDetail>,
    pub fk_edges_checked: usize,
    pub fk_orphan_edges: usize,
    pub fk_checks: Vec<OrphanEdgeCheck>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TwinReport {
    pub ok: bool,
    pub created_at: String,
    pub mode: TwinMode,
    pub source: String,
    pub output: String,
    pub source_engine: String,
    pub output_engine: String,
    pub salt_fingerprint: String,
    pub seed: u64,
    pub graph_hydrated: bool,
    pub mask_config_hydrated: bool,
    pub around: Vec<AroundTarget>,
    pub hops: Option<usize>,
    pub peers: Option<usize>,
    pub tables_total: usize,
    pub source_rows_total: usize,
    pub twin_rows_total: usize,
    pub edge_cases: EdgeCaseStats,
    pub tables: Vec<TableTwinSummary>,
    pub verification: Option<TwinVerifyReport>,
    pub receipt_path: Option<String>,
}
