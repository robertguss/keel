use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use tempfile::tempdir;

#[test]
fn phase4_query_train_score_and_explore_end_to_end() {
    let dir = tempdir().unwrap();

    let customers_csv = dir.path().join("customers.csv");
    std::fs::write(
        &customers_csv,
        "id,name,tier\n1,Alice,pro\n2,Bob,starter\n3,Carol,pro\n",
    )
    .unwrap();
    let orders_jsonl = dir.path().join("orders.jsonl");
    std::fs::write(
        &orders_jsonl,
        "{\"customer_id\":1,\"amount\":250}\n{\"customer_id\":1,\"amount\":150}\n{\"customer_id\":2,\"amount\":80}\n",
    )
    .unwrap();

    let query_out = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args([
            "query",
            "--source",
            "customers=customers.csv",
            "--source",
            "orders=orders.jsonl",
            "SELECT c.name, SUM(o.amount) AS total FROM customers c JOIN orders o ON c.id = o.customer_id GROUP BY c.name ORDER BY total DESC",
            "--out",
            "joined.csv",
            "--format",
            "agent",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let query_json: Value = serde_json::from_slice(&query_out).unwrap();
    assert_eq!(query_json["ok"], true);
    assert_eq!(query_json["row_count"], 2);
    assert_eq!(query_json["rows"][0]["name"], "Alice");
    assert_eq!(query_json["rows"][0]["total"], 400);
    assert!(dir.path().join("joined.csv").is_file());

    let explore_agent = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args(["explore", "customers.csv", "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let explore_json: Value = serde_json::from_slice(&explore_agent).unwrap();
    assert_eq!(explore_json["ok"], true);
    assert_eq!(explore_json["tables"][0]["row_count"], 3);

    let explore_cmd = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args([
            "explore",
            "customers.csv",
            "--cmd",
            "tables; SELECT COUNT(*) AS n FROM customers WHERE tier = 'pro'",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let explore_text = String::from_utf8_lossy(&explore_cmd);
    assert!(explore_text.contains("customers (3 rows"));
    assert!(explore_text.contains("2"));

    let train_csv = dir.path().join("churn.csv");
    let mut csv_body = String::from("id,usage_score,tickets,plan,churned\n");
    for i in 0..120usize {
        let usage = ((i * 13) % 100) as f64 / 10.0;
        let tickets = (i * 5) % 9;
        let plan = if i % 2 == 0 { "starter" } else { "pro" };
        let risk = (10.0 - usage) * 0.6
            + (tickets as f64) * 0.5
            + if plan == "starter" { 2.0 } else { 0.0 };
        let churned = usize::from(risk > 5.5);
        csv_body.push_str(&format!("U{i},{usage:.2},{tickets},{plan},{churned}\n"));
    }
    std::fs::write(&train_csv, csv_body).unwrap();

    let train_out = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args([
            "train",
            "churn.csv",
            "--target",
            "churned",
            "--drop",
            "id",
            "--trees",
            "30",
            "--out",
            "churn_model.txt",
            "--receipt",
            "churn_model.keel.html",
            "--format",
            "agent",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let train_json: Value = serde_json::from_slice(&train_out).unwrap();
    assert_eq!(train_json["ok"], true);
    assert_eq!(train_json["trees_trained"], 30);
    assert!(train_json["metrics"]["auc"].as_f64().unwrap() > 0.85);

    let inspect_model = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args(["inspect", "churn_model.txt", "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let inspect_model_json: Value = serde_json::from_slice(&inspect_model).unwrap();
    assert_eq!(inspect_model_json["num_trees"], 30);

    let score_out = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args([
            "score",
            "score",
            "churn_model.txt",
            "churn.csv",
            "--id-col",
            "id",
            "--shap",
            "--format",
            "agent",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let score_json: Value = serde_json::from_slice(&score_out).unwrap();
    let preds = score_json["predictions"].as_array().unwrap();
    assert_eq!(preds.len(), 120);

    let inspect_receipt = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args(["inspect", "churn_model.keel.html", "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let receipt_json: Value = serde_json::from_slice(&inspect_receipt).unwrap();
    assert_eq!(receipt_json["has_receipt"], true);
    assert_eq!(receipt_json["receipt"]["trees_trained"], 30);

    for cmd in ["query", "train", "explore"] {
        let out = cargo_bin_cmd!("keel")
            .args(["describe", cmd, "--format", "agent"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let val: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(val["name"], cmd);
    }
}
