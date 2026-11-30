use assert_cmd::cargo::cargo_bin_cmd;
use rusqlite::Connection;
use serde_json::Value;
use std::path::Path;
use tempfile::tempdir;

fn seed_project_db(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "
        PRAGMA foreign_keys = ON;
        CREATE TABLE plans (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL
        );
        CREATE TABLE customers (
            id INTEGER PRIMARY KEY,
            plan_id INTEGER NOT NULL REFERENCES plans(id),
            customer_code TEXT NOT NULL,
            full_name TEXT NOT NULL,
            email TEXT NOT NULL,
            phone TEXT NOT NULL
        );
        CREATE TABLE orders (
            id INTEGER PRIMARY KEY,
            customer_id INTEGER NOT NULL REFERENCES customers(id),
            status TEXT NOT NULL,
            amount_cents INTEGER NOT NULL
        );
        CREATE TABLE support_tickets (
            id INTEGER PRIMARY KEY,
            customer_code TEXT NOT NULL,
            subject TEXT NOT NULL,
            notes TEXT
        );
        INSERT INTO plans (id, name) VALUES (1, 'starter'), (2, 'enterprise');
        ",
    )?;

    for i in 1..=60i64 {
        let plan_id = if i % 2 == 0 { 2 } else { 1 };
        conn.execute(
            "INSERT INTO customers (id, plan_id, customer_code, full_name, email, phone) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                i,
                plan_id,
                format!("{}", 500 + i),
                format!("Buyer{i:03} Qwerty{i:03}"),
                format!("buyer{i:03}@saas-example.test"),
                format!("(415) 901-{:04}", 2000 + i)
            ],
        )?;
        let status = if i == 42 { "chargeback" } else { "paid" };
        let amount = if i == 42 { 7_777_777 } else { i * 100 };
        conn.execute(
            "INSERT INTO orders (id, customer_id, status, amount_cents) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![i, i, status, amount],
        )?;
        conn.execute(
            "INSERT INTO support_tickets (id, customer_code, subject, notes) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                i,
                format!("00{}", 500 + i),
                if i == 42 { "Bug repro ticket 42" } else { "General" },
                format!("Contact buyer{i:03}@saas-example.test for details")
            ],
        )?;
    }
    Ok(())
}

#[test]
fn phase2_twin_end_to_end_cli_workflow() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("app.db");
    seed_project_db(&db_path).unwrap();
    let db_url = format!("sqlite://{}", db_path.display());

    let init_out = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args(["init", &db_url, "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let init_json: Value = serde_json::from_slice(&init_out).unwrap();
    assert_eq!(init_json["ok"], true);

    let twin_out = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args([
            "twin",
            "--out",
            "twin.db",
            "--rows",
            "20",
            "--salt",
            "phase2-cli-salt",
            "--receipt",
            "twin.keel.html",
            "--format",
            "agent",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let twin_json: Value = serde_json::from_slice(&twin_out).unwrap();
    assert_eq!(twin_json["ok"], true);
    assert_eq!(twin_json["mode"], "stratified");
    assert_eq!(twin_json["graph_hydrated"], true);
    assert_eq!(twin_json["mask_config_hydrated"], true);
    assert_eq!(twin_json["verification"]["ok"], true);
    assert_eq!(twin_json["verification"]["pii_leaks_found"], 0);
    assert_eq!(twin_json["verification"]["fk_orphan_edges"], 0);

    let inspect_receipt = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args(["inspect", "twin.keel.html", "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let inspect_json: Value = serde_json::from_slice(&inspect_receipt).unwrap();
    assert_eq!(inspect_json["ok"], true);
    assert_eq!(inspect_json["kind"], "keel_html");
    assert_eq!(inspect_json["has_receipt"], true);
    assert_eq!(inspect_json["receipt"]["mode"], "stratified");
    assert_eq!(inspect_json["receipt"]["verification"]["ok"], true);

    let around_out = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args([
            "twin",
            "--around",
            "customers.id=42",
            "--hops",
            "2",
            "--peers",
            "3",
            "--salt",
            "phase2-cli-salt",
            "--out",
            "repro.db",
            "--format",
            "agent",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let around_json: Value = serde_json::from_slice(&around_out).unwrap();
    assert_eq!(around_json["ok"], true);
    assert_eq!(around_json["mode"], "around");
    assert_eq!(around_json["hops"], 2);
    assert_eq!(around_json["peers"], 3);
    assert_eq!(around_json["verification"]["pii_leaks_found"], 0);
    assert_eq!(around_json["verification"]["fk_orphan_edges"], 0);

    let repro_conn = Connection::open(dir.path().join("repro.db")).unwrap();
    let ticket_42: i64 = repro_conn
        .query_row(
            "SELECT COUNT(*) FROM support_tickets WHERE subject = 'Bug repro ticket 42'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(ticket_42, 1);

    let verify_ok = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args(["twin", "verify", "twin.db", "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let verify_ok_json: Value = serde_json::from_slice(&verify_ok).unwrap();
    assert_eq!(verify_ok_json["ok"], true);
    assert_eq!(verify_ok_json["pii_leaks_found"], 0);

    let twin_conn = Connection::open(dir.path().join("twin.db")).unwrap();
    twin_conn
        .execute(
            "UPDATE customers SET email = 'buyer001@saas-example.test' WHERE id = (SELECT id FROM customers LIMIT 1)",
            [],
        )
        .unwrap();
    drop(twin_conn);

    let verify_fail = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args(["twin", "verify", "twin.db", "--format", "agent"])
        .assert()
        .code(1)
        .get_output()
        .stdout
        .clone();
    let verify_fail_json: Value = serde_json::from_slice(&verify_fail).unwrap();
    assert_eq!(verify_fail_json["ok"], false);
    assert!(verify_fail_json["pii_leaks_found"].as_u64().unwrap() >= 1);

    let describe_out = cargo_bin_cmd!("keel")
        .args(["describe", "twin", "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let describe_json: Value = serde_json::from_slice(&describe_out).unwrap();
    assert_eq!(describe_json["name"], "twin");
}
