use assert_cmd::Command;
use rusqlite::Connection;
use rust_xlsxwriter::Workbook;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Output;
use tempfile::TempDir;

fn keel_in(dir: &Path, args: &[&str]) -> std::io::Result<Output> {
    Command::new(env!("CARGO_BIN_EXE_keel"))
        .current_dir(dir)
        .args(args)
        .output()
}

fn json_stdout(output: &Output) -> Result<Value, String> {
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "stdout is not JSON ({error}); stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn assert_success(output: &Output, label: &str) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "{label} failed with {:?}: stdout={} stderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn write_xlsx(path: &Path, rows: &[(&str, &str)]) -> Result<(), Box<dyn std::error::Error>> {
    let mut workbook = Workbook::new();
    let sheet = workbook.add_worksheet();
    sheet.write_string(0, 0, "customer_id")?;
    sheet.write_string(0, 1, "amount")?;
    for (index, (customer_id, amount)) in rows.iter().enumerate() {
        let row = u32::try_from(index + 1)?;
        sheet.write_string(row, 0, *customer_id)?;
        sheet.write_string(row, 1, *amount)?;
    }
    workbook.save(path)?;
    Ok(())
}

fn artifact_count(value: &Value, key: &str) -> u64 {
    value["checked"][key].as_u64().unwrap_or(0)
}

#[test]
fn phase1_project_graph_polymorphic_workflow() -> Result<(), Box<dyn std::error::Error>> {
    let temp = TempDir::new().expect("tempdir");
    let root = temp.path();
    let queries = root.join("queries");
    let bad_queries = root.join("bad_queries");
    let contracts = root.join("contracts");
    fs::create_dir_all(&queries).expect("create queries");
    fs::create_dir_all(&bad_queries).expect("create bad queries");
    fs::create_dir_all(&contracts).expect("create contracts");

    let db = root.join("commerce.db");
    let conn = Connection::open(&db).expect("open sqlite");
    conn.execute_batch(
        "CREATE TABLE customers (
             customer_id TEXT PRIMARY KEY,
             email TEXT,
             notes TEXT
         );
         CREATE TABLE orders (
             order_id INTEGER PRIMARY KEY,
             customer_id TEXT,
             amount REAL,
             status TEXT
         );",
    )
    .expect("create schema");
    for index in 101..=106 {
        conn.execute(
            "INSERT INTO customers VALUES (?1, ?2, 'contact ada@example.com')",
            (format!("00{index}"), format!("u{index}@example.com")),
        )
        .expect("insert customer");
        conn.execute(
            "INSERT INTO orders VALUES (?1, ?2, ?3, ?4)",
            (
                index - 100,
                index.to_string(),
                f64::from(index),
                if index < 106 { "active" } else { "cancelled" },
            ),
        )
        .expect("insert order");
    }
    drop(conn);
    fs::copy(&db, root.join("commerce_changed.db")).expect("copy sqlite");
    let changed_conn =
        Connection::open(root.join("commerce_changed.db")).expect("open changed sqlite");
    changed_conn
        .execute("UPDATE orders SET amount = 999.0 WHERE order_id = 1", [])
        .expect("change sqlite row");
    drop(changed_conn);

    fs::create_dir_all(root.join(".keel")).expect("create .keel");
    fs::write(
        root.join(".keel/rules.toml"),
        "[[table_rules]]\ntable = \"orders\"\nrequired_filters = [\"status\"]\nseverity = \"high\"\n",
    )
    .expect("write rules");
    fs::write(
        queries.join("clean.sql"),
        "SELECT o.order_id, c.customer_id, o.amount\nFROM orders o\nJOIN customers c ON LTRIM(o.customer_id, '0') = LTRIM(c.customer_id, '0')\nWHERE o.status = 'active'\n",
    )
    .expect("write clean sql");
    fs::write(
        queries.join("v2.sql"),
        "SELECT o.order_id, c.customer_id, o.amount\nFROM orders o\nJOIN customers c ON LTRIM(o.customer_id, '0') = LTRIM(c.customer_id, '0')\nWHERE o.status = 'active' AND o.amount > 102.0\n",
    )
    .expect("write v2 sql");
    fs::write(
        bad_queries.join("broken.sql"),
        "SELECT o.order_id, c.nonexistent_col\nFROM orders o\nJOIN customers c ON o.customer_id = c.customer_id\n",
    )
    .expect("write broken sql");
    fs::write(
        root.join("orders_a.csv"),
        "customer_id,amount\n101,10.5\n102,20.0\n",
    )
    .expect("write csv a");
    fs::write(
        root.join("orders_b.csv"),
        "customer_id,amount\n101,10.5\n102,21.0\n103,30.0\n",
    )
    .expect("write csv b");
    write_xlsx(
        &root.join("orders_a.xlsx"),
        &[("101", "10.5"), ("102", "20.0")],
    )?;
    write_xlsx(
        &root.join("orders_b.xlsx"),
        &[("101", "10.5"), ("102", "21.0"), ("103", "30.0")],
    )?;
    fs::write(
        root.join("runkeel.toml"),
        "[pipeline]\nname = \"orders\"\nmax_parallel = 2\n\n[[steps]]\nid = \"extract_orders\"\nkind = \"shell\"\ncmd = \"echo extract\"\n\n[[steps]]\nid = \"validate_orders\"\nkind = \"shell\"\ndepends_on = [\"extract_orders\"]\ncmd = \"echo validate\"\n",
    )
    .expect("write pipeline");

    let output = keel_in(
        root,
        &[
            "data",
            "infer",
            "orders_a.csv",
            "--contract-format",
            "odcs",
            "-o",
            "contracts/orders.odcs.yaml",
        ],
    )?;
    assert_success(&output, "data infer")?;
    let output = keel_in(root, &["fea", "init", "--out", "features.fea.toml"])?;
    assert_success(&output, "fea init")?;

    let db_url = format!("sqlite://{}", db.display());
    let output = keel_in(root, &["init", &db_url, "--format", "agent"])?;
    assert_success(&output, "keel init")?;
    let init = json_stdout(&output)?;
    assert_eq!(init["ok"], true);
    assert_eq!(init["table_count"], 2);
    assert_eq!(init["inferred_fk_count"], 1);
    assert!(root.join(".keel/mask.toml").is_file());

    let output = keel_in(root, &["inspect", "--format", "agent"])?;
    assert_success(&output, "project inspect")?;
    let inspect = json_stdout(&output)?;
    assert_eq!(inspect["kind"], "project_graph");
    assert_eq!(inspect["table_count"], 2);
    assert_eq!(inspect["inferred_fk_count"], 1);
    assert_eq!(inspect["pii_column_count"], 2);

    for target in ["orders_a.xlsx", "orders_a.csv"] {
        let output = keel_in(root, &["inspect", target, "--format", "agent"])?;
        assert_success(&output, "polymorphic inspect")?;
        assert!(
            !output.stdout.is_empty(),
            "empty inspect output for {target}"
        );
    }

    let output = keel_in(root, &["check", "--format", "agent"])?;
    assert_eq!(output.status.code(), Some(1));
    let failing_check = json_stdout(&output)?;
    assert_eq!(failing_check["graph_grounded"], true);
    assert!(artifact_count(&failing_check, "contracts") >= 1);
    assert!(artifact_count(&failing_check, "sql_files") >= 3);
    assert!(artifact_count(&failing_check, "feature_specs") >= 1);
    assert!(artifact_count(&failing_check, "pipelines") >= 1);
    let codes = failing_check["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .filter_map(|finding| finding["code"].as_str())
        .collect::<Vec<_>>();
    assert!(codes.contains(&"SK_UNKNOWN_COLUMN"));
    assert!(codes.contains(&"G001_JOIN_NORMALIZATION"));

    let output = keel_in(root, &["check", "queries", "--format", "agent"])?;
    assert_success(&output, "clean check")?;
    let clean_check = json_stdout(&output)?;
    assert_eq!(clean_check["ok"], true);
    assert_eq!(clean_check["graph_grounded"], true);
    assert_eq!(artifact_count(&clean_check, "sql_files"), 2);
    assert_eq!(clean_check["error_count"], 0);

    let output = keel_in(
        root,
        &["audit", "bad_queries/broken.sql", "--format", "agent"],
    )?;
    assert_eq!(output.status.code(), Some(1));
    let broken_audit = json_stdout(&output)?;
    assert_eq!(broken_audit["hydrated"]["db"], true);
    assert_eq!(broken_audit["hydrated"]["rules"], true);
    assert_eq!(broken_audit["hydrated"]["graph_grounded"], true);
    let codes = broken_audit["findings"]
        .as_array()
        .expect("audit findings")
        .iter()
        .filter_map(|finding| finding["code"].as_str())
        .collect::<Vec<_>>();
    assert!(codes.contains(&"SK_UNKNOWN_COLUMN"));
    assert!(codes.contains(&"G001_JOIN_NORMALIZATION"));
    assert!(codes.contains(&"S006_DOMAIN_RULE_MISSING_FILTER"));

    let output = keel_in(
        &queries,
        &[
            "audit",
            "clean.sql",
            "--assert",
            "final_rows == 5",
            "--format",
            "agent",
        ],
    )?;
    assert_success(&output, "hydrated sqlite audit")?;
    let clean_audit = json_stdout(&output)?;
    assert_eq!(clean_audit["ok"], true);
    assert_eq!(clean_audit["hydrated"]["db"], true);
    assert_eq!(clean_audit["hydrated"]["rules"], true);
    assert_eq!(clean_audit["hydrated"]["graph_grounded"], true);
    assert_eq!(clean_audit["db_engine"], "sqlite");
    assert_eq!(clean_audit["final_row_count"], 5);
    assert!(
        clean_audit["waterfall"]
            .as_array()
            .expect("waterfall")
            .len()
            >= 3
    );
    assert_eq!(clean_audit["assertions"][0]["passed"], true);

    let output = keel_in(
        root,
        &[
            "diff",
            "queries/clean.sql",
            "queries/v2.sql",
            "--format",
            "agent",
        ],
    )?;
    assert_success(&output, "live sql diff")?;
    let diff = json_stdout(&output)?;
    assert_eq!(diff["baseline_rows"], 5);
    assert_eq!(diff["candidate_rows"], 3);
    assert_eq!(diff["row_delta"], -2);

    let left_table = format!("sqlite://{}#orders", db.display());
    let right_table = format!(
        "sqlite://{}#orders",
        root.join("commerce_changed.db").display()
    );
    let output = keel_in(
        root,
        &["diff", &left_table, &right_table, "--format", "agent"],
    )?;
    assert_success(&output, "auto-key table diff")?;
    let table_diff = json_stdout(&output)?;
    assert_eq!(table_diff["key_diff"]["keys"][0], "order_id");
    assert_eq!(table_diff["key_diff"]["changed_rows"], 1);

    for (left, right) in [
        ("orders_a.csv", "orders_b.csv"),
        ("orders_a.xlsx", "orders_b.xlsx"),
    ] {
        let output = keel_in(root, &["diff", left, right, "--format", "agent"])?;
        assert_success(&output, "polymorphic file diff")?;
        assert!(!output.stdout.is_empty(), "empty diff output for {left}");
    }

    let masked = root.join("masked.db");
    let masked_url = format!("sqlite://{}", masked.display());
    let output = keel_in(
        root,
        &["mask", "mask", &db_url, &masked_url, "--format", "agent"],
    )?;
    assert_success(&output, "hydrated mask")?;
    let mask_report = json_stdout(&output)?;
    assert_eq!(mask_report["ok"], true);
    assert!(masked.is_file());
    let conn = Connection::open(&masked).expect("open masked sqlite");
    let mut statement = conn
        .prepare("SELECT email, notes FROM customers")
        .expect("prepare masked query");
    let rows = statement
        .query_map([], |row| {
            Ok(format!(
                "{}|{}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?
            ))
        })
        .expect("query masked rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect masked rows");
    let masked_text = rows.join("\n");
    for index in 101..=106 {
        assert!(!masked_text.contains(&format!("u{index}@example.com")));
    }
    assert!(!masked_text.contains("ada@example.com"));
    assert!(masked_text.contains("@example."));
    Ok(())
}
