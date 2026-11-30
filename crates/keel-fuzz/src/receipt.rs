use crate::model::{FuzzReport, FuzzSeverity};

fn esc(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn render_fuzz_receipt_html(report: &FuzzReport) -> String {
    let badge_cls = if report.ok { "pass" } else { "fail" };
    let mut rows = String::new();
    for finding in &report.findings {
        let sev = match finding.severity {
            FuzzSeverity::High => ("bad", "HIGH"),
            FuzzSeverity::Medium => ("warn", "MEDIUM"),
            FuzzSeverity::Info => ("ok", "INFO"),
        };
        rows.push_str(&format!(
            "<tr><td><span class=\"pill {}\">{}</span></td><td><code>{}</code></td><td><code>{}</code></td><td>{}</td><td>{}</td></tr>\n",
            sev.0,
            sev.1,
            esc(&finding.code),
            esc(&finding.target),
            esc(&finding.message),
            esc(&finding.fix_hint),
        ));
    }
    if rows.is_empty() {
        rows.push_str(
            "<tr><td colspan=\"5\">No adversarial mutation vulnerabilities detected.</td></tr>",
        );
    }

    let receipt_json = serde_json::to_string(report)
        .unwrap_or_else(|_| "{}".to_string())
        .replace("</", "<\\/");

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>keel fuzz Adversarial SQL Receipt</title>
<style>
  :root {{ --bg:#0b1020; --card:#12192e; --border:#23304d; --fg:#e6edf7; --muted:#93a4c3; --ok:#22c55e; --warn:#f59e0b; --bad:#ef4444; --accent:#38bdf8; }}
  @media (prefers-color-scheme: light) {{ :root {{ --bg:#f6f8fc; --card:#fff; --border:#dbe3f0; --fg:#0f172a; --muted:#475569; --ok:#15803d; --warn:#b45309; --bad:#b91c1c; --accent:#0284c7; }} }}
  body {{ font-family: ui-sans-serif, system-ui, sans-serif; background:var(--bg); color:var(--fg); margin:0; padding:32px 20px; }}
  .wrap {{ max-width:960px; margin:0 auto; display:flex; flex-direction:column; gap:20px; }}
  .card {{ background:var(--card); border:1px solid var(--border); border-radius:12px; padding:18px 22px; }}
  .header {{ display:flex; justify-content:space-between; align-items:center; gap:12px; flex-wrap:wrap; }}
  .badge {{ padding:6px 14px; border-radius:999px; font-weight:700; font-size:0.85rem; }}
  .badge.pass {{ background:color-mix(in srgb,var(--ok) 16%,transparent); color:var(--ok); }}
  .badge.fail {{ background:color-mix(in srgb,var(--bad) 16%,transparent); color:var(--bad); }}
  .meta {{ color:var(--muted); font-size:0.875rem; }}
  table {{ width:100%; border-collapse:collapse; font-size:0.9rem; }}
  th, td {{ text-align:left; padding:9px 10px; border-bottom:1px solid var(--border); }}
  code {{ font-family: ui-monospace, monospace; color:var(--accent); }}
  .pill {{ padding:2px 8px; border-radius:999px; font-size:0.78rem; font-weight:600; }}
  .pill.ok {{ background:color-mix(in srgb,var(--ok) 15%,transparent); color:var(--ok); }}
  .pill.warn {{ background:color-mix(in srgb,var(--warn) 15%,transparent); color:var(--warn); }}
  .pill.bad {{ background:color-mix(in srgb,var(--bad) 15%,transparent); color:var(--bad); }}
</style>
</head>
<body>
<div class="wrap">
  <section class="card header">
    <div>
      <h1>keel fuzz Adversarial SQL Receipt</h1>
      <div class="meta">Query: <code>{}</code> &middot; Scenarios: <strong>{}</strong> &middot; Baseline rows: <strong>{}</strong></div>
    </div>
    <span class="badge {}">{}</span>
  </section>
  <section class="card">
    <h2>Findings (high={} &middot; medium={} &middot; info={})</h2>
    <table>
      <thead><tr><th>Severity</th><th>Code</th><th>Target</th><th>Message</th><th>Fix Hint</th></tr></thead>
      <tbody>{}</tbody>
    </table>
  </section>
</div>
<script type="application/keel-receipt+json">{}</script>
</body>
</html>
"#,
        esc(&report.query_label),
        report.scenarios_run,
        report.baseline.row_count,
        badge_cls,
        esc(&report.verdict),
        report.high_count,
        report.medium_count,
        report.info_count,
        rows,
        receipt_json
    )
}
