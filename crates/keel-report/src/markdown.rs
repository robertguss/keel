use crate::model::PrGateReport;

pub fn render_pr_comment_md(report: &PrGateReport) -> String {
    let mut out = String::new();
    let status = if report.ok { "PASS" } else { "FAIL" };
    out.push_str(&format!("## Keel PR Gate — **{status}**\n\n"));
    if let Some(base) = &report.base_ref {
        out.push_str(&format!(
            "- Base ref: `{base}` | Changed files inspected: **{}**\n",
            report.changed_files.len()
        ));
    } else {
        out.push_str(&format!(
            "- Files inspected: **{}**\n",
            report.changed_files.len()
        ));
    }
    out.push_str(&format!(
        "- Errors: **{}** | Warnings: **{}**\n\n",
        report.error_count, report.warning_count
    ));

    out.push_str("| Gate | Status | Checked | Errors | Warnings | Summary |\n");
    out.push_str("|---|---|---:|---:|---:|---|\n");
    for gate in &report.gates {
        out.push_str(&format!(
            "| `{}` | **{}** | {} | {} | {} | {} |\n",
            gate.name,
            gate.verdict,
            gate.checked_count,
            gate.error_count,
            gate.warning_count,
            gate.summary.replace('|', "\\|")
        ));
    }

    if !report.findings.is_empty() {
        out.push_str("\n<details>\n<summary>Findings (");
        out.push_str(&report.findings.len().to_string());
        out.push_str(")</summary>\n\n");
        out.push_str("| Severity | Category | Code | File | Message | Fix Hint |\n");
        out.push_str("|---|---|---|---|---|---|\n");
        for finding in &report.findings {
            out.push_str(&format!(
                "| `{}` | `{}` | `{}` | `{}` | {} | {} |\n",
                finding.severity,
                finding.category,
                finding.code,
                finding.file,
                finding.message.replace('|', "\\|"),
                finding.fix_hint.replace('|', "\\|"),
            ));
        }
        out.push_str("\n</details>\n");
    }
    out
}
