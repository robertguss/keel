use keel_train::{TrainObjective, TrainOptions, train_model};
use scorekeel::lgbm::LgbmModel;
use scorekeel::shap::explain_row;
use std::collections::HashMap;
use tempfile::tempdir;

#[test]
fn trains_binary_and_regression_models_scored_by_scorekeel_with_exact_treeshap() {
    let dir = tempdir().unwrap();

    let bin_csv = dir.path().join("churn.csv");
    let mut csv_body = String::from("id,usage_score,support_tickets,plan,churned\n");
    for i in 0..160usize {
        let usage = ((i * 17) % 100) as f64 / 10.0;
        let tickets = (i * 7) % 10;
        let plan = match i % 3 {
            0 => "starter",
            1 => "growth",
            _ => "enterprise",
        };
        let risk = (10.0 - usage) * 0.6
            + (tickets as f64) * 0.5
            + if plan == "starter" { 2.0 } else { 0.0 };
        let churned = usize::from(risk > 5.8);
        let usage_str = if i % 19 == 0 {
            String::new()
        } else {
            format!("{usage:.2}")
        };
        csv_body.push_str(&format!("C{i},{usage_str},{tickets},{plan},{churned}\n"));
    }
    std::fs::write(&bin_csv, csv_body).unwrap();

    let bin_model_path = dir.path().join("churn_lgbm.txt");
    let bin_receipt = dir.path().join("churn.keel.html");
    let mut bin_opts = TrainOptions::new(&bin_csv, "churned", &bin_model_path);
    bin_opts.objective = TrainObjective::Binary;
    bin_opts.drop_columns = vec!["id".to_string()];
    bin_opts.num_trees = 40;
    bin_opts.max_depth = 4;
    bin_opts.receipt_html = Some(bin_receipt.clone());

    let bin_report = train_model(&bin_opts).unwrap();
    assert!(bin_report.ok);
    assert_eq!(bin_report.trees_trained, 40);
    assert_eq!(bin_report.categorical_features, vec!["plan".to_string()]);
    assert!(
        bin_report.metrics.auc.unwrap_or(0.0) > 0.85,
        "expected strong binary AUC > 0.85, got {:?}",
        bin_report.metrics
    );

    let parsed = LgbmModel::from_file(&bin_model_path).unwrap();
    assert_eq!(parsed.trees.len(), 40);
    assert_eq!(parsed.feature_names.len(), 3);

    let mut rec = HashMap::new();
    rec.insert("usage_score".to_string(), "1.2".to_string());
    rec.insert("support_tickets".to_string(), "8".to_string());
    rec.insert("plan".to_string(), "starter".to_string());
    let x = parsed.encode_record(&rec);
    let raw_score: f64 = parsed.trees.iter().map(|t| t.predict_row(&x)).sum();
    let (expected_value, shap_vals) = explain_row(&parsed, &x);
    let shap_sum: f64 = shap_vals.iter().sum();
    assert!(
        ((expected_value + shap_sum) - raw_score).abs() < 1e-4,
        "TreeSHAP efficiency axiom violated: ev={expected_value} + sum={shap_sum} != raw={raw_score}"
    );
    let high_risk_prob = 1.0 / (1.0 + (-raw_score).exp());
    assert!(
        high_risk_prob > 0.65,
        "expected high churn risk > 0.65, got {high_risk_prob}"
    );

    let reg_csv = dir.path().join("revenue.csv");
    let mut reg_body = String::from("seats,months,tier,arr\n");
    for i in 1..=120usize {
        let seats = (i % 25) + 1;
        let months = ((i * 3) % 24) + 1;
        let tier = if i % 2 == 0 { "pro" } else { "basic" };
        let mult = if tier == "pro" { 120.0 } else { 50.0 };
        let arr = (seats as f64) * mult + (months as f64) * 15.0;
        reg_body.push_str(&format!("{seats},{months},{tier},{arr:.2}\n"));
    }
    std::fs::write(&reg_csv, reg_body).unwrap();

    let reg_model_path = dir.path().join("arr_lgbm.txt");
    let mut reg_opts = TrainOptions::new(&reg_csv, "arr", &reg_model_path);
    reg_opts.objective = TrainObjective::Regression;
    reg_opts.num_trees = 50;
    reg_opts.max_depth = 4;
    let reg_report = train_model(&reg_opts).unwrap();
    assert!(reg_report.ok);
    assert!(
        reg_report.metrics.r2.unwrap_or(0.0) > 0.85,
        "expected strong regression R2 > 0.85, got {:?}",
        reg_report.metrics
    );
    let parsed_reg = LgbmModel::from_file(&reg_model_path).unwrap();
    assert_eq!(parsed_reg.trees.len(), 50);

    let receipt_html = std::fs::read_to_string(&bin_receipt).unwrap();
    assert!(receipt_html.contains("<script type=\"application/keel-receipt+json\">"));

    let jsonl_train = dir.path().join("train.jsonl");
    let jsonl_valid = dir.path().join("valid.jsonl");
    let mut train_lines = String::new();
    let mut valid_lines = String::new();
    for i in 0..80usize {
        let x1 = (i % 20) as f64;
        let x2 = if i % 3 == 0 { "high" } else { "low" };
        let y = usize::from(x1 > 10.0 || x2 == "high");
        let line = format!("{{\"x1\":{x1},\"x2\":\"{x2}\",\"y\":{y}}}\n");
        if i < 60 {
            train_lines.push_str(&line);
        } else {
            valid_lines.push_str(&line);
        }
    }
    std::fs::write(&jsonl_train, train_lines).unwrap();
    std::fs::write(&jsonl_valid, valid_lines).unwrap();
    let jsonl_model = dir.path().join("jsonl_model.txt");
    let mut jopts = TrainOptions::new(&jsonl_train, "y", &jsonl_model);
    jopts.valid_input = Some(jsonl_valid);
    jopts.early_stopping = Some(5);
    jopts.num_trees = 25;
    let jrep = train_model(&jopts).unwrap();
    assert!(jrep.ok);
    assert_eq!(jrep.metrics.valid_rows, 20);

    let mut bad_opts = TrainOptions::new(&jsonl_train, "missing_col", &jsonl_model);
    assert_eq!(train_model(&bad_opts).unwrap_err().code(), "E_CONFIG");
    bad_opts.target = "y".to_string();
    bad_opts.num_trees = 0;
    assert_eq!(train_model(&bad_opts).unwrap_err().code(), "E_CONFIG");
    assert_eq!(
        TrainObjective::parse("regression"),
        Some(TrainObjective::Regression)
    );
    assert_eq!(TrainObjective::parse("nope"), None);
}
