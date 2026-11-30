use crate::model::TwinReport;

fn esc(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn render_twin_receipt_html(report: &TwinReport) -> String {
    let status_cls = if report.ok { "pass" } else { "fail" };
    let status_lbl = if report.ok {
        "PASS — ZERO PII LEAKS & FK-INTACT"
    } else {
        "FAIL — ATTENTION REQUIRED"
    };
    let mode_lbl = match report.mode {
        crate::model::TwinMode::Stratified => "stratified",
        crate::model::TwinMode::Around => "around",
    };

    let mut table_rows = String::new();
    for table in &report.tables {
        let masked_desc = if table.masked_columns.is_empty() {
            "none".to_string()
        } else {
            table.masked_columns.join(", ")
        };
        table_rows.push_str(&format!(
            "<tr><td><code>{}</code></td><td>{} / {}</td><td>{}</td><td><code>{}</code></td></tr>\n",
            esc(&table.table),
            table.twin_rows,
            table.source_rows,
            table.edge_case_rows,
            esc(&masked_desc),
        ));
    }

    let mut verify_section = String::new();
    if let Some(verify) = &report.verification {
        let leak_cls = if verify.pii_leaks_found == 0 {
            "ok"
        } else {
            "bad"
        };
        let fk_cls = if verify.fk_orphan_edges == 0 {
            "ok"
        } else {
            "bad"
        };
        verify_section.push_str(&format!(
            "<section class=\"card\"><h2>Verification Summary</h2><p>PII columns checked: <strong>{}</strong> &middot; Leaks: <span class=\"pill {leak_cls}\">{}</span> &middot; FK edges checked: <strong>{}</strong> &middot; Orphan edges: <span class=\"pill {fk_cls}\">{}</span></p>",
            verify.pii_columns_checked,
            verify.pii_leaks_found,
            verify.fk_edges_checked,
            verify.fk_orphan_edges
        ));
        if !verify.fk_checks.is_empty() {
            verify_section.push_str("<table><thead><tr><th>Edge</th><th>Kind</th><th>Normalization</th><th>Checked Keys</th><th>Orphans</th></tr></thead><tbody>");
            for check in &verify.fk_checks {
                let kind = if check.inferred {
                    "inferred"
                } else {
                    "declared"
                };
                let norm = check.normalization.as_deref().unwrap_or("none");
                let pill_cls = if check.orphan_values == 0 {
                    "ok"
                } else {
                    "bad"
                };
                verify_section.push_str(&format!(
                    "<tr><td><code>{}.{} &rarr; {}.{}</code></td><td>{kind}</td><td><code>{}</code></td><td>{}</td><td><span class=\"pill {pill_cls}\">{}</span></td></tr>",
                    esc(&check.from_table),
                    esc(&check.from_column),
                    esc(&check.to_table),
                    esc(&check.to_column),
                    esc(norm),
                    check.checked_values,
                    check.orphan_values
                ));
            }
            verify_section.push_str("</tbody></table>");
        }
        verify_section.push_str("</section>");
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
<title>keel twin Compliance &amp; Provenance Receipt</title>
<style>
  :root {{
    --bg: #0b1020; --card: #12192e; --border: #23304d;
    --fg: #e6edf7; --muted: #93a4c3;
    --ok: #22c55e; --bad: #ef4444; --accent: #38bdf8;
  }}
  @media (prefers-color-scheme: light) {{
    :root {{
      --bg: #f6f8fc; --card: #ffffff; --border: #dbe3f0;
      --fg: #0f172a; --muted: #475569;
      --ok: #15803d; --bad: #b91c1c; --accent: #0284c7;
    }}
  }}
  * {{ box-sizing: border-box; }}
  body {{ font-family: ui-sans-serif, system-ui, -apple-system, sans-serif; background: var(--bg); color: var(--fg); margin: 0; padding: 32px 20px; line-height: 1.5; }}
  .wrap {{ max-width: 960px; margin: 0 auto; display: flex; flex-direction: column; gap: 20px; }}
  .header {{ display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 12px; padding: 20px 24px; background: var(--card); border: 1px solid var(--border); border-radius: 12px; }}
  .header h1 {{ margin: 0; font-size: 1.25rem; }}
  .meta {{ color: var(--muted); font-size: 0.875rem; }}
  .badge {{ padding: 6px 14px; border-radius: 999px; font-weight: 700; font-size: 0.85rem; }}
  .badge.pass {{ background: color-mix(in srgb, var(--ok) 16%, transparent); color: var(--ok); border: 1px solid color-mix(in srgb, var(--ok) 45%, transparent); }}
  .badge.fail {{ background: color-mix(in srgb, var(--bad) 16%, transparent); color: var(--bad); border: 1px solid color-mix(in srgb, var(--bad) 45%, transparent); }}
  .kpis {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(160px, 1fr)); gap: 12px; }}
  .kpi {{ background: var(--card); border: 1px solid var(--border); border-radius: 10px; padding: 14px 16px; }}
  .kpi .lbl {{ color: var(--muted); font-size: 0.78rem; text-transform: uppercase; }}
  .kpi .val {{ font-size: 1.3rem; font-weight: 700; margin-top: 4px; }}
  .card {{ background: var(--card); border: 1px solid var(--border); border-radius: 12px; padding: 18px 22px; }}
  .card h2 {{ margin: 0 0 12px; font-size: 1rem; }}
  table {{ width: 100%; border-collapse: collapse; font-size: 0.9rem; }}
  th, td {{ text-align: left; padding: 9px 10px; border-bottom: 1px solid var(--border); }}
  th {{ color: var(--muted); font-weight: 600; font-size: 0.8rem; text-transform: uppercase; }}
  code {{ font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 0.86em; color: var(--accent); }}
  .pill {{ display: inline-block; padding: 2px 8px; border-radius: 999px; font-size: 0.78rem; font-weight: 600; }}
  .pill.ok {{ background: color-mix(in srgb, var(--ok) 15%, transparent); color: var(--ok); }}
  .pill.bad {{ background: color-mix(in srgb, var(--bad) 15%, transparent); color: var(--bad); }}
</style>
</head>
<body>
<div class="wrap">
  <header class="header">
    <div>
      <h1>keel twin Zero-PII &amp; Integrity Receipt</h1>
      <div class="meta">Created at <code>{}</code> &middot; Mode: <code>{}</code> &middot; Salt fingerprint: <code>{}</code> &middot; Seed: <code>{}</code></div>
      <div class="meta">Source: <code>{}</code> &rarr; Twin: <code>{}</code></div>
    </div>
    <span class="badge {}">{}</span>
  </header>
  <div class="kpis">
    <div class="kpi"><div class="lbl">Tables</div><div class="val">{}</div></div>
    <div class="kpi"><div class="lbl">Twin / Source Rows</div><div class="val">{} / {}</div></div>
    <div class="kpi"><div class="lbl">Edge Cases Preserved</div><div class="val">{}</div></div>
    <div class="kpi"><div class="lbl">Graph Hydrated</div><div class="val">{}</div></div>
  </div>
  <section class="card">
    <h2>Tables</h2>
    <table>
      <thead><tr><th>Table</th><th>Twin / Source Rows</th><th>Edge Cases</th><th>Masked Columns</th></tr></thead>
      <tbody>{}</tbody>
    </table>
  </section>
  {}
</div>
<script type="application/keel-receipt+json">{}</script>
</body>
</html>
"#,
        esc(&report.created_at),
        mode_lbl,
        esc(&report.salt_fingerprint),
        report.seed,
        esc(&report.source),
        esc(&report.output),
        status_cls,
        status_lbl,
        report.tables_total,
        report.twin_rows_total,
        report.source_rows_total,
        report.edge_cases.total_edge_case_rows,
        report.graph_hydrated,
        table_rows,
        verify_section,
        receipt_json
    )
}
