use keel_graph::DataGraph;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MutationKind {
    NullInjection,
    DuplicateJoinKey,
    EmptyTable,
    ZeroAndNegativeValues,
    CaseAndWhitespaceDrift,
    AllNullColumn,
}

impl MutationKind {
    pub fn all() -> Vec<Self> {
        vec![
            Self::NullInjection,
            Self::DuplicateJoinKey,
            Self::EmptyTable,
            Self::ZeroAndNegativeValues,
            Self::CaseAndWhitespaceDrift,
            Self::AllNullColumn,
        ]
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NullInjection => "null_injection",
            Self::DuplicateJoinKey => "duplicate_join_key",
            Self::EmptyTable => "empty_table",
            Self::ZeroAndNegativeValues => "zero_and_negative_values",
            Self::CaseAndWhitespaceDrift => "case_and_whitespace_drift",
            Self::AllNullColumn => "all_null_column",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "null_injection" | "null" => Some(Self::NullInjection),
            "duplicate_join_key" | "dup_key" | "duplicate" => Some(Self::DuplicateJoinKey),
            "empty_table" | "empty" => Some(Self::EmptyTable),
            "zero_and_negative_values" | "zero" | "numeric" => Some(Self::ZeroAndNegativeValues),
            "case_and_whitespace_drift" | "case" | "drift" => Some(Self::CaseAndWhitespaceDrift),
            "all_null_column" | "all_null" => Some(Self::AllNullColumn),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FuzzSeverity {
    High,
    Medium,
    Info,
}

#[derive(Debug, Clone)]
pub struct FuzzOptions {
    pub db: String,
    pub sql: String,
    pub query_label: String,
    pub mutations: Vec<MutationKind>,
    pub assertions: Vec<String>,
    pub strict: bool,
    pub graph: Option<DataGraph>,
    pub receipt_html: Option<PathBuf>,
    pub timeout_secs: u64,
}

impl FuzzOptions {
    pub fn new(db: impl Into<String>, sql: impl Into<String>) -> Self {
        Self {
            db: db.into(),
            sql: sql.into(),
            query_label: "<query>".to_string(),
            mutations: MutationKind::all(),
            assertions: Vec::new(),
            strict: false,
            graph: None,
            receipt_html: None,
            timeout_secs: 30,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QuerySnapshot {
    pub row_count: usize,
    pub columns: Vec<String>,
    pub numeric_sums: BTreeMap<String, f64>,
    pub null_counts: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssertionOutcome {
    pub expression: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FuzzFinding {
    pub code: String,
    pub severity: FuzzSeverity,
    pub mutation: MutationKind,
    pub target: String,
    pub message: String,
    pub fix_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutationOutcome {
    pub mutation: MutationKind,
    pub target: String,
    pub description: String,
    pub runtime_error: Option<String>,
    pub mutated_rows: Option<usize>,
    pub row_delta: Option<i64>,
    pub new_null_columns: Vec<String>,
    pub inflated_sum_columns: Vec<String>,
    pub assertions: Vec<AssertionOutcome>,
    pub findings_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FuzzReport {
    pub ok: bool,
    pub verdict: String,
    pub created_at: String,
    pub query_label: String,
    pub query_preview: String,
    pub db: String,
    pub baseline: QuerySnapshot,
    pub scenarios_run: usize,
    pub high_count: usize,
    pub medium_count: usize,
    pub info_count: usize,
    pub outcomes: Vec<MutationOutcome>,
    pub findings: Vec<FuzzFinding>,
    pub receipt_path: Option<String>,
}
