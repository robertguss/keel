use keel_fuzz::{FuzzOptions, MutationKind, fuzz_query};
use rusqlite::Connection;
use std::path::Path;
use tempfile::tempdir;

fn seed_fuzz_db(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "
        CREATE TABLE customers (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            segment TEXT NOT NULL
        );
        CREATE TABLE orders (
            id INTEGER PRIMARY KEY,
            customer_id INTEGER NOT NULL,
            status TEXT NOT NULL,
            amount_cents INTEGER NOT NULL,
            qty INTEGER NOT NULL
        );
        INSERT INTO customers (id, name, segment) VALUES
            (1, 'Acme', 'pro'),
            (2, 'Beta', 'pro'),
            (3, 'Gamma', 'starter');
        INSERT INTO orders (id, customer_id, status, amount_cents, qty) VALUES
            (10, 1, 'paid', 1000, 2),
            (11, 2, 'paid', 2000, 4);
        ",
    )?;
    Ok(())
}

#[test]
fn fuzz_catches_not_in_null_collapse_div_zero_fanout_and_case_drift() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("app.db");
    seed_fuzz_db(&db_path).unwrap();
    let db_url = format!("sqlite://{}", db_path.display());

    let mut not_in_opts = FuzzOptions::new(
        db_url.clone(),
        "SELECT id FROM customers WHERE id NOT IN (SELECT customer_id FROM orders)",
    );
    not_in_opts.mutations = vec![MutationKind::NullInjection];
    let not_in_report = fuzz_query(&not_in_opts).unwrap();
    assert!(!not_in_report.ok);
    assert!(
        not_in_report
            .findings
            .iter()
            .any(|f| f.code == "FUZZ_NULL_COLLAPSE"),
        "expected FUZZ_NULL_COLLAPSE: {:?}",
        not_in_report.findings
    );

    let mut div_opts = FuzzOptions::new(
        db_url.clone(),
        "SELECT id, amount_cents / qty AS unit_price FROM orders",
    );
    div_opts.mutations = vec![MutationKind::ZeroAndNegativeValues];
    let div_report = fuzz_query(&div_opts).unwrap();
    assert!(!div_report.ok);
    assert!(
        div_report
            .findings
            .iter()
            .any(|f| f.code == "FUZZ_DIV_ZERO_NULL"),
        "expected FUZZ_DIV_ZERO_NULL: {:?}",
        div_report.findings
    );

    let mut fanout_opts = FuzzOptions::new(
        db_url.clone(),
        "SELECT SUM(o.amount_cents) AS rev FROM orders o JOIN customers c ON o.customer_id = c.id",
    );
    fanout_opts.mutations = vec![MutationKind::DuplicateJoinKey];
    let fanout_report = fuzz_query(&fanout_opts).unwrap();
    assert!(!fanout_report.ok);
    assert!(
        fanout_report
            .findings
            .iter()
            .any(|f| f.code == "FUZZ_FANOUT_INFLATION"),
        "expected FUZZ_FANOUT_INFLATION: {:?}",
        fanout_report.findings
    );

    let mut case_opts = FuzzOptions::new(
        db_url.clone(),
        "SELECT COUNT(*) AS paid_cnt FROM orders WHERE status = 'paid'",
    );
    case_opts.mutations = vec![MutationKind::CaseAndWhitespaceDrift];
    let case_report = fuzz_query(&case_opts).unwrap();
    assert!(
        case_report
            .findings
            .iter()
            .any(|f| f.code == "FUZZ_CASE_WHITESPACE_SENSITIVE"),
        "expected FUZZ_CASE_WHITESPACE_SENSITIVE: {:?}",
        case_report.findings
    );

    let receipt = dir.path().join("clean.keel.html");
    let mut clean_opts = FuzzOptions::new(
        db_url,
        "SELECT c.id, COALESCE(SUM(o.amount_cents), 0) AS rev \
         FROM customers c \
         LEFT JOIN (SELECT customer_id, SUM(amount_cents) AS amount_cents FROM orders WHERE LOWER(TRIM(status)) = 'paid' GROUP BY customer_id) o \
           ON o.customer_id = c.id \
         GROUP BY c.id",
    );
    clean_opts.assertions = vec!["COUNT(*) >= 0".to_string()];
    clean_opts.receipt_html = Some(receipt.clone());
    let clean_report = fuzz_query(&clean_opts).unwrap();
    assert!(
        clean_report.ok,
        "defensive query should pass fuzzing: {:?}",
        clean_report.findings
    );
    let html = std::fs::read_to_string(&receipt).unwrap();
    assert!(html.contains("<script type=\"application/keel-receipt+json\">"));

    let mut empty_opts = FuzzOptions::new(
        format!("sqlite://{}", db_path.display()),
        "SELECT c.id, SUM(o.amount_cents) AS rev FROM customers c INNER JOIN orders o ON o.customer_id = c.id GROUP BY c.id",
    );
    empty_opts.mutations = vec![MutationKind::EmptyTable, MutationKind::AllNullColumn];
    empty_opts.assertions = vec!["COUNT(*) > 0".to_string()];
    let empty_report = fuzz_query(&empty_opts).unwrap();
    assert!(!empty_report.ok);
    assert!(
        empty_report
            .findings
            .iter()
            .any(|f| f.code == "FUZZ_EMPTY_JOIN_COLLAPSE")
    );
    assert!(
        empty_report
            .findings
            .iter()
            .any(|f| f.code == "FUZZ_ASSERTION_FAILED")
    );

    let dml_opts = FuzzOptions::new(
        format!("sqlite://{}", db_path.display()),
        "DELETE FROM orders",
    );
    let dml_err = fuzz_query(&dml_opts).unwrap_err();
    assert_eq!(dml_err.code(), "E_CONFIG");
    assert_eq!(
        MutationKind::parse("null"),
        Some(MutationKind::NullInjection)
    );
    assert_eq!(MutationKind::parse("bogus"), None);
}
