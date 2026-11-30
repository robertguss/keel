use crate::model::{KeelReportBundle, ReportFinding, ReportKpi};

fn esc(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn severity_class(severity: &str) -> &'static str {
    match severity.to_ascii_lowercase().as_str() {
        "error" | "high" | "fail" | "bad" => "bad",
        "warn" | "warning" | "medium" => "warn",
        "ok" | "pass" | "info" => "ok",
        _ => "neutral",
    }
}

fn render_kpis(kpis: &[ReportKpi]) -> String {
    let mut out = String::new();
    for kpi in kpis {
        let tone = severity_class(&kpi.tone);
        out.push_str(&format!(
            "<div class=\"kpi {tone}\"><div class=\"lbl\">{}</div><div class=\"val\">{}</div></div>",
            esc(&kpi.label),
            esc(&kpi.value)
        ));
    }
    out
}

fn render_findings_table(findings: &[ReportFinding]) -> String {
    if findings.is_empty() {
        return "<p class=\"muted\">No findings in this section.</p>".to_string();
    }
    let mut out = String::from(
        "<table><thead><tr><th>Severity</th><th>Category</th><th>Code</th><th>File</th><th>Message</th><th>Fix Hint</th></tr></thead><tbody>",
    );
    for finding in findings {
        let cls = severity_class(&finding.severity);
        out.push_str(&format!(
            "<tr data-sev=\"{cls}\"><td><span class=\"pill {cls}\">{}</span></td><td>{}</td><td><code>{}</code></td><td><code>{}</code></td><td>{}</td><td>{}</td></tr>\n",
            esc(&finding.severity.to_ascii_uppercase()),
            esc(&finding.category),
            esc(&finding.code),
            esc(&finding.file),
            esc(&finding.message),
            esc(&finding.fix_hint),
        ));
    }
    out.push_str("</tbody></table>");
    out
}

pub fn render_bundle_html(bundle: &KeelReportBundle) -> String {
    let badge_cls = if bundle.ok { "pass" } else { "fail" };
    let mut sections_html = String::new();
    for section in &bundle.sections {
        let kpi_strip = if section.kpis.is_empty() {
            String::new()
        } else {
            format!(
                "<div class=\"kpis small\">{}</div>",
                render_kpis(&section.kpis)
            )
        };
        sections_html.push_str(&format!(
            "<section class=\"card\" id=\"{}\"><h2>{}</h2><p class=\"meta\">{}</p>{}{}</section>\n",
            esc(&section.id),
            esc(&section.title),
            esc(&section.summary),
            kpi_strip,
            render_findings_table(&section.findings),
        ));
    }

    let receipt_json = serde_json::to_string(bundle)
        .unwrap_or_else(|_| "{}".to_string())
        .replace("</", "<\\/");

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>{}</title>
<style>
  :root {{
    --bg: #0b1020; --card: #12192e; --border: #23304d;
    --fg: #e6edf7; --muted: #93a4c3;
    --ok: #22c55e; --warn: #f59e0b; --bad: #ef4444; --accent: #38bdf8;
  }}
  @media (prefers-color-scheme: light) {{
    :root {{
      --bg: #f6f8fc; --card: #ffffff; --border: #dbe3f0;
      --fg: #0f172a; --muted: #475569;
      --ok: #15803d; --warn: #b45309; --bad: #b91c1c; --accent: #0284c7;
    }}
  }}
  * {{ box-sizing: border-box; }}
  body {{ font-family: ui-sans-serif, system-ui, -apple-system, sans-serif; background: var(--bg); color: var(--fg); margin: 0; padding: 32px 20px; line-height: 1.5; }}
  .wrap {{ max-width: 1080px; margin: 0 auto; display: flex; flex-direction: column; gap: 20px; }}
  .card {{ background: var(--card); border: 1px solid var(--border); border-radius: 12px; padding: 18px 22px; }}
  .header {{ display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 12px; }}
  .header h1 {{ margin: 0; font-size: 1.35rem; }}
  .meta, .muted {{ color: var(--muted); font-size: 0.875rem; }}
  .badge {{ padding: 6px 14px; border-radius: 999px; font-weight: 700; font-size: 0.85rem; }}
  .badge.pass {{ background: color-mix(in srgb, var(--ok) 16%, transparent); color: var(--ok); border: 1px solid color-mix(in srgb, var(--ok) 45%, transparent); }}
  .badge.fail {{ background: color-mix(in srgb, var(--bad) 16%, transparent); color: var(--bad); border: 1px solid color-mix(in srgb, var(--bad) 45%, transparent); }}
  .kpis {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(150px, 1fr)); gap: 12px; margin-bottom: 12px; }}
  .kpi {{ background: var(--card); border: 1px solid var(--border); border-radius: 10px; padding: 12px 14px; }}
  .kpi.bad {{ border-color: color-mix(in srgb, var(--bad) 55%, var(--border)); }}
  .kpi.warn {{ border-color: color-mix(in srgb, var(--warn) 55%, var(--border)); }}
  .kpi.ok {{ border-color: color-mix(in srgb, var(--ok) 45%, var(--border)); }}
  .kpi .lbl {{ color: var(--muted); font-size: 0.75rem; text-transform: uppercase; letter-spacing: 0.04em; }}
  .kpi .val {{ font-size: 1.25rem; font-weight: 700; margin-top: 3px; }}
  .filters {{ display: flex; gap: 8px; flex-wrap: wrap; }}
  .filters button {{ background: var(--card); color: var(--fg); border: 1px solid var(--border); border-radius: 8px; padding: 6px 12px; cursor: pointer; font-size: 0.82rem; }}
  .filters button.active {{ border-color: var(--accent); color: var(--accent); }}
  table {{ width: 100%; border-collapse: collapse; font-size: 0.88rem; margin-top: 8px; }}
  th, td {{ text-align: left; padding: 8px 10px; border-bottom: 1px solid var(--border); vertical-align: top; }}
  th {{ color: var(--muted); font-weight: 600; font-size: 0.78rem; text-transform: uppercase; }}
  code {{ font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 0.85em; color: var(--accent); }}
  .pill {{ display: inline-block; padding: 2px 8px; border-radius: 999px; font-size: 0.75rem; font-weight: 600; }}
  .pill.ok {{ background: color-mix(in srgb, var(--ok) 15%, transparent); color: var(--ok); }}
  .pill.warn {{ background: color-mix(in srgb, var(--warn) 15%, transparent); color: var(--warn); }}
  .pill.bad {{ background: color-mix(in srgb, var(--bad) 15%, transparent); color: var(--bad); }}
  .pill.neutral {{ background: color-mix(in srgb, var(--muted) 15%, transparent); color: var(--muted); }}
</style>
</head>
<body>
<div class="wrap">
  <header class="card header">
    <div>
      <h1>{}</h1>
      <div class="meta">Generated at <code>{}</code> &middot; Project: <code>{}</code></div>
    </div>
    <span class="badge {}">{}</span>
  </header>
  <div class="kpis">{}</div>
  <div class="filters">
    <button type="button" class="active" data-filter="all">All Findings</button>
    <button type="button" data-filter="bad">High / Error</button>
    <button type="button" data-filter="warn">Medium / Warn</button>
  </div>
  {}
</div>
<script>
document.querySelectorAll('.filters button').forEach(btn => {{
  btn.addEventListener('click', () => {{
    document.querySelectorAll('.filters button').forEach(b => b.classList.remove('active'));
    btn.classList.add('active');
    const mode = btn.getAttribute('data-filter');
    document.querySelectorAll('tr[data-sev]').forEach(row => {{
      row.style.display = (mode === 'all' || row.getAttribute('data-sev') === mode) ? '' : 'none';
    }});
  }});
}});
</script>
<script type="application/keel-receipt+json">{}</script>
</body>
</html>
"#,
        esc(&bundle.title),
        esc(&bundle.title),
        esc(&bundle.created_at),
        esc(&bundle.project_root),
        badge_cls,
        esc(&bundle.verdict),
        render_kpis(&bundle.kpis),
        sections_html,
        receipt_json
    )
}
