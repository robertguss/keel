use assert_cmd::cargo::cargo_bin_cmd;
use rusqlite::Connection;
use serde_json::Value;
use std::path::Path;
use std::process::Command;
use tempfile::tempdir;

fn seed_phase3_db(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "
        PRAGMA foreign_keys = ON;
        CREATE TABLE customers (
            id INTEGER PRIMARY KEY,
            full_name TEXT NOT NULL,
            email TEXT NOT NULL
        );
        CREATE TABLE orders (
            id INTEGER PRIMARY KEY,
            customer_id INTEGER NOT NULL REFERENCES customers(id),
            status TEXT NOT NULL,
            amount_cents INTEGER NOT NULL,
            qty INTEGER NOT NULL
        );
        INSERT INTO customers (id, full_name, email) VALUES
            (1, 'Buyer001 Qwerty', 'buyer001@phase3.test'),
            (2, 'Buyer002 Qwerty', 'buyer002@phase3.test'),
            (3, 'Buyer003 Qwerty', 'buyer003@phase3.test');
        INSERT INTO orders (id, customer_id, status, amount_cents, qty) VALUES
            (10, 1, 'paid', 1200, 2),
            (11, 2, 'paid', 2400, 4);
        ",
    )?;
    Ok(())
}

#[test]
fn phase3_fuzz_report_and_pr_gate_end_to_end() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("app.db");
    seed_phase3_db(&db_path).unwrap();
    let db_url = format!("sqlite://{}", db_path.display());

    std::fs::create_dir_all(dir.path().join("queries")).unwrap();
    let clean_sql = "SELECT c.id, COALESCE(SUM(o.amount_cents), 0) AS rev \
                     FROM customers c \
                     LEFT JOIN (SELECT customer_id, SUM(amount_cents) AS amount_cents FROM orders WHERE LOWER(TRIM(status)) = 'paid' GROUP BY customer_id) o \
                       ON o.customer_id = c.id \
                     GROUP BY c.id;";
    let buggy_sql = "SELECT id, amount_cents / qty AS unit_price FROM orders WHERE customer_id NOT IN (SELECT id FROM customers);";
    std::fs::write(dir.path().join("queries/clean.sql"), clean_sql).unwrap();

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

    let fuzz_clean = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args([
            "fuzz",
            "queries/clean.sql",
            "--receipt",
            "clean-fuzz.keel.html",
            "--format",
            "agent",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let fuzz_clean_json: Value = serde_json::from_slice(&fuzz_clean).unwrap();
    assert_eq!(fuzz_clean_json["ok"], true);
    assert!(fuzz_clean_json["scenarios_run"].as_u64().unwrap() > 0);

    let inspect_fuzz = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args(["inspect", "clean-fuzz.keel.html", "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let inspect_fuzz_json: Value = serde_json::from_slice(&inspect_fuzz).unwrap();
    assert_eq!(inspect_fuzz_json["has_receipt"], true);
    assert_eq!(inspect_fuzz_json["receipt"]["ok"], true);

    let fuzz_buggy = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args([
            "fuzz",
            "--query",
            "SELECT id, amount_cents / qty AS unit_price FROM orders",
            "--format",
            "agent",
        ])
        .assert()
        .code(1)
        .get_output()
        .stdout
        .clone();
    let fuzz_buggy_json: Value = serde_json::from_slice(&fuzz_buggy).unwrap();
    assert_eq!(fuzz_buggy_json["ok"], false);
    assert!(fuzz_buggy_json["high_count"].as_u64().unwrap() >= 1);

    let report_out = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args([
            "report",
            "--out",
            "dossier.keel.html",
            "--title",
            "Phase 3 Dossier",
            "--audit",
            "queries/clean.sql",
            "--fuzz",
            "queries/clean.sql",
            "--input",
            "clean-fuzz.keel.html",
            "--format",
            "agent",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let report_json: Value = serde_json::from_slice(&report_out).unwrap();
    assert_eq!(report_json["ok"], true);
    assert!(report_json["sections"].as_u64().unwrap() >= 4);

    let inspect_dossier = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args(["inspect", "dossier.keel.html", "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let dossier_json: Value = serde_json::from_slice(&inspect_dossier).unwrap();
    assert_eq!(dossier_json["has_receipt"], true);
    assert_eq!(dossier_json["receipt"]["title"], "Phase 3 Dossier");

    assert!(
        Command::new("git")
            .current_dir(dir.path())
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .current_dir(dir.path())
            .args(["add", "queries/clean.sql"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .current_dir(dir.path())
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-q",
                "-m",
                "init",
            ])
            .status()
            .unwrap()
            .success()
    );

    let gate_pass = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args([
            "pr-gate",
            "--all",
            "--verify-graph",
            "--fuzz-changed",
            "--report",
            "pr-pass.keel.html",
            "--github-comment",
            "pr-pass.md",
            "--format",
            "agent",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let gate_pass_json: Value = serde_json::from_slice(&gate_pass).unwrap();
    assert_eq!(gate_pass_json["ok"], true);
    let md_pass = std::fs::read_to_string(dir.path().join("pr-pass.md")).unwrap();
    assert!(md_pass.contains("Keel PR Gate — **PASS**"));

    std::fs::write(dir.path().join("queries/buggy.sql"), buggy_sql).unwrap();

    let gate_fail = cargo_bin_cmd!("keel")
        .current_dir(dir.path())
        .args([
            "pr-gate",
            "--fuzz-changed",
            "--github-comment",
            "pr-fail.md",
            "--format",
            "agent",
        ])
        .assert()
        .code(1)
        .get_output()
        .stdout
        .clone();
    let gate_fail_json: Value = serde_json::from_slice(&gate_fail).unwrap();
    assert_eq!(gate_fail_json["ok"], false);
    assert!(gate_fail_json["error_count"].as_u64().unwrap() >= 1);
    let md_fail = std::fs::read_to_string(dir.path().join("pr-fail.md")).unwrap();
    assert!(md_fail.contains("Keel PR Gate — **FAIL**"));

    for cmd in ["fuzz", "report", "pr-gate"] {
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
