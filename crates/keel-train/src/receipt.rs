use crate::model::TrainReport;

fn esc(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn render_train_receipt_html(report: &TrainReport) -> String {
    let mut feat_rows = String::new();
    for fi in report.feature_importances.iter().take(20) {
        feat_rows.push_str(&format!(
            "<tr><td><code>{}</code></td><td>{:.4}</td><td>{}</td></tr>\n",
            esc(&fi.feature),
            fi.gain,
            fi.splits
        ));
    }

    let primary_metric = match report.objective {
        crate::model::TrainObjective::Binary => format!(
            "AUC={:.4} &middot; Accuracy={:.4} &middot; Brier={:.4}",
            report.metrics.auc.unwrap_or(0.0),
            report.metrics.accuracy.unwrap_or(0.0),
            report.metrics.brier.unwrap_or(0.0)
        ),
        crate::model::TrainObjective::Regression => format!(
            "RMSE={:.4} &middot; MAE={:.4} &middot; R&sup2;={:.4}",
            report.metrics.rmse.unwrap_or(0.0),
            report.metrics.mae.unwrap_or(0.0),
            report.metrics.r2.unwrap_or(0.0)
        ),
    };

    let receipt_json = serde_json::to_string(report)
        .unwrap_or_else(|_| "{}".to_string())
        .replace("</", "<\\/");

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>keel train Model Card Receipt</title>
<style>
  :root {{ --bg:#0b1020; --card:#12192e; --border:#23304d; --fg:#e6edf7; --muted:#93a4c3; --ok:#22c55e; --accent:#38bdf8; }}
  @media (prefers-color-scheme: light) {{ :root {{ --bg:#f6f8fc; --card:#fff; --border:#dbe3f0; --fg:#0f172a; --muted:#475569; --ok:#15803d; --accent:#0284c7; }} }}
  body {{ font-family: ui-sans-serif, system-ui, sans-serif; background:var(--bg); color:var(--fg); margin:0; padding:32px 20px; }}
  .wrap {{ max-width:920px; margin:0 auto; display:flex; flex-direction:column; gap:20px; }}
  .card {{ background:var(--card); border:1px solid var(--border); border-radius:12px; padding:18px 22px; }}
  .meta {{ color:var(--muted); font-size:0.875rem; }}
  table {{ width:100%; border-collapse:collapse; font-size:0.9rem; }}
  th, td {{ text-align:left; padding:8px 10px; border-bottom:1px solid var(--border); }}
  code {{ font-family: ui-monospace, monospace; color:var(--accent); }}
</style>
</head>
<body>
<div class="wrap">
  <section class="card">
    <h1>keel train Model Card</h1>
    <div class="meta">Objective: <code>{}</code> &middot; Target: <code>{}</code> &middot; Trees: <strong>{}</strong> &middot; Features: <strong>{}</strong></div>
    <div class="meta">Output: <code>{}</code> &middot; SHA-256: <code>{}</code></div>
    <p>{}</p>
  </section>
  <section class="card">
    <h2>Feature Importances (Split Gain)</h2>
    <table>
      <thead><tr><th>Feature</th><th>Total Gain</th><th>Splits</th></tr></thead>
      <tbody>{}</tbody>
    </table>
  </section>
</div>
<script type="application/keel-receipt+json">{}</script>
</body>
</html>
"#,
        report.objective.as_str(),
        esc(&report.target),
        report.trees_trained,
        report.num_features,
        esc(&report.output),
        esc(&report.model_sha256[..16.min(report.model_sha256.len())]),
        primary_metric,
        feat_rows,
        receipt_json
    )
}
