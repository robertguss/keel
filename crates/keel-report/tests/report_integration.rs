use keel_report::{
    GateResult, KeelReportBundle, PrGateReport, REPORT_SCHEMA_VERSION, ReportFinding, ReportKpi,
    ReportSection, render_bundle_html, render_pr_comment_md,
};

#[test]
fn report_html_embeds_parseable_receipt_and_markdown_renders_pr_table() {
    let bundle = KeelReportBundle {
        schema_version: REPORT_SCHEMA_VERSION,
        title: "Commerce Project Dossier".to_string(),
        created_at: "2026-11-30T00:00:00Z".to_string(),
        ok: false,
        verdict: "FAIL".to_string(),
        project_root: "/tmp/project".to_string(),
        kpis: vec![
            ReportKpi {
                label: "Errors".to_string(),
                value: "1".to_string(),
                tone: "bad".to_string(),
            },
            ReportKpi {
                label: "Warnings".to_string(),
                value: "0".to_string(),
                tone: "ok".to_string(),
            },
        ],
        sections: vec![ReportSection {
            id: "check".to_string(),
            title: "Offline Quality Gate".to_string(),
            summary: "1 error across 2 SQL files".to_string(),
            kpis: vec![],
            findings: vec![ReportFinding {
                category: "sql".to_string(),
                severity: "error".to_string(),
                file: "queries/revenue.sql".to_string(),
                code: "SK_UNKNOWN_COLUMN".to_string(),
                message: "Unknown column orders.bad_col".to_string(),
                fix_hint: "Check schema columns".to_string(),
            }],
            raw_json: None,
        }],
    };

    let html = render_bundle_html(&bundle);
    assert!(html.contains("<!DOCTYPE html>"));
    assert!(html.contains("Commerce Project Dossier"));
    let open = "<script type=\"application/keel-receipt+json\">";
    let start = html.find(open).unwrap() + open.len();
    let end = html[start..].find("</script>").unwrap() + start;
    let parsed: KeelReportBundle = serde_json::from_str(&html[start..end]).unwrap();
    assert_eq!(parsed.title, "Commerce Project Dossier");
    assert!(!parsed.ok);
    assert_eq!(parsed.sections[0].findings[0].code, "SK_UNKNOWN_COLUMN");

    let pr = PrGateReport {
        ok: false,
        verdict: "FAIL".to_string(),
        created_at: "2026-11-30T00:00:00Z".to_string(),
        base_ref: Some("main".to_string()),
        project_root: "/tmp/project".to_string(),
        changed_files: vec!["queries/revenue.sql".to_string()],
        gates: vec![GateResult {
            name: "check".to_string(),
            ok: false,
            verdict: "FAIL".to_string(),
            checked_count: 1,
            error_count: 1,
            warning_count: 0,
            summary: "1 error".to_string(),
        }],
        error_count: 1,
        warning_count: 0,
        findings: bundle.sections[0].findings.clone(),
        report_path: None,
        comment_path: None,
    };
    let md = render_pr_comment_md(&pr);
    assert!(md.contains("Keel PR Gate — **FAIL**"));
    assert!(md.contains("SK_UNKNOWN_COLUMN"));
    assert!(md.contains("<details>"));
}
