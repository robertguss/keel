pub mod html;
pub mod markdown;
pub mod model;

pub use html::render_bundle_html;
pub use markdown::render_pr_comment_md;
pub use model::{
    GateResult, KeelReportBundle, PrGateReport, REPORT_SCHEMA_VERSION, ReportFinding, ReportKpi,
    ReportSection,
};
