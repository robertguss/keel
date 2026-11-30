use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const REPORT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportKpi {
    pub label: String,
    pub value: String,
    pub tone: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportFinding {
    pub category: String,
    pub severity: String,
    pub file: String,
    pub code: String,
    pub message: String,
    pub fix_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportSection {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub kpis: Vec<ReportKpi>,
    pub findings: Vec<ReportFinding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_json: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeelReportBundle {
    pub schema_version: u32,
    pub title: String,
    pub created_at: String,
    pub ok: bool,
    pub verdict: String,
    pub project_root: String,
    pub kpis: Vec<ReportKpi>,
    pub sections: Vec<ReportSection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateResult {
    pub name: String,
    pub ok: bool,
    pub verdict: String,
    pub checked_count: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrGateReport {
    pub ok: bool,
    pub verdict: String,
    pub created_at: String,
    pub base_ref: Option<String>,
    pub project_root: String,
    pub changed_files: Vec<String>,
    pub gates: Vec<GateResult>,
    pub error_count: usize,
    pub warning_count: usize,
    pub findings: Vec<ReportFinding>,
    pub report_path: Option<String>,
    pub comment_path: Option<String>,
}
