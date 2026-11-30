use assert_cmd::Command;
use rusqlite::Connection;
use serde_json::Value;
use std::fs;
use tempfile::TempDir;

#[test]
fn init_graph_pack_info_agent_workflow() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    let db = root.join("commerce.db");
    let conn = Connection::open(&db).expect("open sqlite");
    conn.execute_batch(
        "CREATE TABLE customers (customer_id TEXT PRIMARY KEY, email TEXT);
         CREATE TABLE orders (order_id INTEGER PRIMARY KEY, customer_id TEXT, amount REAL);
         INSERT INTO customers VALUES ('00101','ada@example.com'),('00102','grace@example.com');
         INSERT INTO orders VALUES (1,'101',120.5),(2,'102',80.0);",
    )
    .expect("create sqlite fixture");
    drop(conn);
    let db_url = format!("sqlite://{}", db.display());
    let root_arg = root.display().to_string();

    let output = Command::cargo_bin("keel")
        .expect("keel binary")
        .args(["init", &db_url, "--dir", &root_arg, "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let init: Value = serde_json::from_slice(&output).expect("init json");
    assert_eq!(init["ok"], true);
    assert_eq!(init["table_count"], 2);
    assert!(root.join(".keel/keel.toml").is_file());
    assert!(root.join(".keel/graph.json").is_file());
    assert!(root.join(".keel/mask.toml").is_file());
    assert!(
        fs::read_to_string(root.join(".keel/keel.toml"))
            .expect("read config")
            .contains("[database]")
    );

    let output = Command::cargo_bin("keel")
        .expect("keel binary")
        .args(["graph", "show", "--dir", &root_arg, "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let show: Value = serde_json::from_slice(&output).expect("show json");
    assert_eq!(show["ok"], true);
    assert_eq!(show["section"], "all");
    assert_eq!(show["data"]["tables"].as_array().expect("tables").len(), 2);

    let output = Command::cargo_bin("keel")
        .expect("keel binary")
        .args(["graph", "verify", "--dir", &root_arg, "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let verify: Value = serde_json::from_slice(&output).expect("verify json");
    assert_eq!(verify["ok"], true);
    assert_eq!(verify["fingerprint_changed"], false);

    let conn = Connection::open(&db).expect("reopen sqlite");
    conn.execute_batch("ALTER TABLE customers DROP COLUMN email;")
        .expect("drop column");
    drop(conn);
    let output = Command::cargo_bin("keel")
        .expect("keel binary")
        .args(["graph", "verify", "--dir", &root_arg, "--format", "agent"])
        .assert()
        .code(1)
        .get_output()
        .stdout
        .clone();
    let failed_verify: Value = serde_json::from_slice(&output).expect("failed verify json");
    assert_eq!(failed_verify["ok"], false);
    assert!(
        failed_verify["breaking_change_count"]
            .as_u64()
            .expect("breaking count")
            >= 1
    );

    let output = Command::cargo_bin("keel")
        .expect("keel binary")
        .args([
            "graph",
            "refresh",
            "--dir",
            &root_arg,
            "--update-mask",
            "--format",
            "agent",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let refresh: Value = serde_json::from_slice(&output).expect("refresh json");
    assert_eq!(refresh["ok"], true);
    assert_eq!(refresh["fingerprint_changed"], true);

    let output = Command::cargo_bin("keel")
        .expect("keel binary")
        .args(["pack", "info", "canvas", "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let pack: Value = serde_json::from_slice(&output).expect("pack json");
    assert_eq!(pack["ok"], true);
    assert_eq!(pack["name"], "canvas");
    assert_eq!(pack["legacy_name"], "dapkeel");
    assert_eq!(pack["enabled"], true);
    assert!(
        pack["subcommands"]
            .as_array()
            .expect("subcommands")
            .iter()
            .any(|name| name == "syncdb")
    );

    Command::cargo_bin("keel")
        .expect("keel binary")
        .args(["pack", "info", "missing", "--format", "agent"])
        .assert()
        .code(2);
}
