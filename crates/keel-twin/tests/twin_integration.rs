use keel_graph::{BuildOptions, build_graph};
use keel_twin::{AroundTarget, TwinError, TwinMode, TwinOptions, create_twin, verify_twin};
use rusqlite::Connection;
use std::path::Path;
use std::str::FromStr;
use tempfile::tempdir;

fn seed_commerce_db(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "
        PRAGMA foreign_keys = ON;
        CREATE TABLE plans (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            monthly_cents INTEGER NOT NULL
        );
        CREATE TABLE customers (
            id INTEGER PRIMARY KEY,
            plan_id INTEGER NOT NULL REFERENCES plans(id),
            customer_code TEXT NOT NULL,
            sis_user_id TEXT NOT NULL,
            full_name TEXT NOT NULL,
            email TEXT NOT NULL,
            phone TEXT NOT NULL,
            ssn TEXT NOT NULL
        );
        CREATE TABLE orders (
            id INTEGER PRIMARY KEY,
            customer_id INTEGER NOT NULL REFERENCES customers(id),
            status TEXT NOT NULL,
            amount_cents INTEGER NOT NULL,
            coupon_code TEXT
        );
        CREATE TABLE support_tickets (
            id INTEGER PRIMARY KEY,
            customer_code TEXT NOT NULL,
            subject TEXT NOT NULL,
            notes TEXT
        );
        CREATE TABLE billing_records (
            id INTEGER PRIMARY KEY,
            external_id TEXT NOT NULL,
            total_cents INTEGER NOT NULL
        );
        ",
    )?;

    conn.execute_batch(
        "
        INSERT INTO plans (id, name, monthly_cents) VALUES
            (1, 'starter', 1900),
            (2, 'growth', 7900),
            (3, 'enterprise', 29900);
        ",
    )?;

    for i in 1..=80i64 {
        let plan_id = ((i - 1) % 3) + 1;
        let code = format!("{}", 1000 + i);
        let sis_user_id = format!("200{:04}", i);
        let full_name = format!("ClientPerson{i:03} Zylstra{i:03}");
        let email = format!("client{i:03}@acme-corp.test");
        let phone = format!("(415) 820-{:04}", 1000 + i);
        let ssn = format!("123-45-{:04}", 1000 + i);
        conn.execute(
            "INSERT INTO customers (id, plan_id, customer_code, sis_user_id, full_name, email, phone, ssn) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![i, plan_id, code, sis_user_id, full_name, email, phone, ssn],
        )?;
        conn.execute(
            "INSERT INTO billing_records (id, external_id, total_cents) VALUES (?1, ?2, ?3)",
            rusqlite::params![i, sis_user_id, i * 1000],
        )?;
    }

    let mut order_id = 1i64;
    for i in 1..=80i64 {
        for j in 0..4i64 {
            let status = if order_id == 77 || order_id == 199 {
                "chargeback"
            } else if order_id % 7 == 0 {
                "refunded"
            } else {
                "paid"
            };
            let amount_cents = if order_id == 150 {
                99_999_999
            } else if order_id == 151 {
                -500
            } else if order_id == 152 {
                0
            } else {
                1000 + (order_id * 17)
            };
            let coupon_code: Option<String> = if order_id == 10 {
                Some(String::new())
            } else if order_id % 11 == 0 {
                None
            } else {
                Some(format!("SAVE{}", j + 1))
            };
            conn.execute(
                "INSERT INTO orders (id, customer_id, status, amount_cents, coupon_code) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![order_id, i, status, amount_cents, coupon_code],
            )?;
            order_id += 1;
        }
    }

    let mut ticket_id = 1i64;
    for i in 1..=80i64 {
        let padded_code = format!("00{}", 1000 + i);
        for t in 0..2i64 {
            let subject = if i == 42 && t == 0 {
                "Urgent invoice bug for customer 42"
            } else {
                "Routine question"
            };
            let notes: Option<String> = if ticket_id % 15 == 0 {
                None
            } else {
                Some(format!(
                    "Follow up with client{i:03}@acme-corp.test or call (415) 820-{:04} ref 123-45-{:04}",
                    1000 + i,
                    1000 + i
                ))
            };
            conn.execute(
                "INSERT INTO support_tickets (id, customer_code, subject, notes) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![ticket_id, padded_code, subject, notes],
            )?;
            ticket_id += 1;
        }
    }
    Ok(())
}

#[test]
fn stratified_twin_preserves_edge_cases_fk_integrity_and_zero_pii_leaks() {
    let dir = tempdir().unwrap();
    let src_path = dir.path().join("prod.db");
    let twin_a = dir.path().join("twin_a.db");
    let twin_b = dir.path().join("twin_b.db");
    let receipt_path = dir.path().join("twin.keel.html");
    seed_commerce_db(&src_path).unwrap();

    let src_url = format!("sqlite://{}", src_path.display());
    let graph = build_graph(&src_url, dir.path(), &BuildOptions::default()).unwrap();

    assert!(
        graph.inferred_fks.iter().any(|edge| {
            edge.from_table == "support_tickets"
                && edge.from_column == "customer_code"
                && edge.to_table == "customers"
                && edge.to_column == "customer_code"
        }),
        "expected inferred strip_leading_zeros FK between support_tickets.customer_code and customers.customer_code: {:?}",
        graph.inferred_fks
    );

    let mut opts = TwinOptions::new(src_url.clone(), twin_a.display().to_string());
    opts.rows_per_table = Some(25);
    opts.seed = 1337;
    opts.salt = "unit-test-secret-salt".to_string();
    opts.graph = Some(graph.clone());
    opts.graph_hydrated = true;
    opts.receipt_html = Some(receipt_path.clone());

    let report_a = create_twin(&opts).unwrap();
    assert!(report_a.ok, "twin report should pass: {report_a:?}");
    assert_eq!(report_a.mode, TwinMode::Stratified);
    assert!(report_a.twin_rows_total < report_a.source_rows_total);
    assert!(report_a.edge_cases.rare_category_rows > 0);
    assert!(report_a.edge_cases.numeric_extreme_rows > 0);
    assert!(report_a.edge_cases.null_rows > 0);

    let verification = report_a.verification.as_ref().unwrap();
    assert!(verification.ok, "verification failed: {verification:?}");
    assert_eq!(verification.pii_leaks_found, 0);
    assert_eq!(verification.fk_orphan_edges, 0);

    let billing_summary = report_a
        .tables
        .iter()
        .find(|table| table.table == "billing_records")
        .unwrap();
    assert!(
        billing_summary
            .propagated_fk_masked_columns
            .iter()
            .any(|col| col.starts_with("external_id:")),
        "expected FK equivalence class mask propagation to billing_records.external_id: {:?}",
        billing_summary.propagated_fk_masked_columns
    );

    let twin_conn = Connection::open(&twin_a).unwrap();
    let chargebacks: i64 = twin_conn
        .query_row(
            "SELECT COUNT(*) FROM orders WHERE status = 'chargeback'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        chargebacks >= 1,
        "rare chargeback category must be preserved"
    );

    let max_amt: i64 = twin_conn
        .query_row("SELECT MAX(amount_cents) FROM orders", [], |r| r.get(0))
        .unwrap();
    let min_amt: i64 = twin_conn
        .query_row("SELECT MIN(amount_cents) FROM orders", [], |r| r.get(0))
        .unwrap();
    assert_eq!(max_amt, 99_999_999);
    assert_eq!(min_amt, -500);

    let null_coupons: i64 = twin_conn
        .query_row(
            "SELECT COUNT(*) FROM orders WHERE coupon_code IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(null_coupons >= 1, "NULL edge case must be preserved");

    let leaked_email_count: i64 = twin_conn
        .query_row(
            "SELECT COUNT(*) FROM customers WHERE email LIKE '%@acme-corp.test'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(leaked_email_count, 0);

    let leaked_notes_email: i64 = twin_conn
        .query_row(
            "SELECT COUNT(*) FROM support_tickets WHERE notes LIKE '%@acme-corp.test%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(leaked_notes_email, 0);

    let normalized_join_matches: i64 = twin_conn
        .query_row(
            "SELECT COUNT(*) FROM support_tickets t JOIN customers c ON LTRIM(t.customer_code, '0') = LTRIM(c.customer_code, '0')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let ticket_count: i64 = twin_conn
        .query_row("SELECT COUNT(*) FROM support_tickets", [], |r| r.get(0))
        .unwrap();
    assert!(ticket_count > 0);
    assert_eq!(normalized_join_matches, ticket_count);

    let billing_join_matches: i64 = twin_conn
        .query_row(
            "SELECT COUNT(*) FROM billing_records b JOIN customers c ON b.external_id = c.sis_user_id",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let billing_count: i64 = twin_conn
        .query_row("SELECT COUNT(*) FROM billing_records", [], |r| r.get(0))
        .unwrap();
    assert!(billing_count > 0);
    assert_eq!(billing_join_matches, billing_count);

    opts.output = twin_b.display().to_string();
    opts.receipt_html = None;
    let report_b = create_twin(&opts).unwrap();
    assert_eq!(report_a.twin_rows_total, report_b.twin_rows_total);

    let receipt_html = std::fs::read_to_string(&receipt_path).unwrap();
    assert!(receipt_html.contains("<script type=\"application/keel-receipt+json\">"));
    assert!(
        receipt_html.contains("PASS — ZERO PII LEAKS &amp; FK-INTACT")
            || receipt_html.contains("PASS — ZERO PII LEAKS & FK-INTACT")
    );
}

#[test]
fn around_mode_extracts_nhop_neighborhood_across_declared_and_inferred_fks() {
    let dir = tempdir().unwrap();
    let src_path = dir.path().join("prod.db");
    let repro_path = dir.path().join("repro.db");
    seed_commerce_db(&src_path).unwrap();

    let src_url = format!("sqlite://{}", src_path.display());
    let graph = build_graph(&src_url, dir.path(), &BuildOptions::default()).unwrap();

    let mut opts = TwinOptions::new(src_url.clone(), repro_path.display().to_string());
    opts.around = vec![AroundTarget::from_str("customers.id=42").unwrap()];
    opts.hops = 2;
    opts.peers = 3;
    opts.seed = 42;
    opts.salt = "around-test-salt".to_string();
    opts.graph = Some(graph.clone());
    opts.graph_hydrated = true;

    let report = create_twin(&opts).unwrap();
    assert!(report.ok, "around twin failed: {report:?}");
    assert_eq!(report.mode, TwinMode::Around);
    assert_eq!(report.hops, Some(2));
    assert_eq!(report.peers, Some(3));

    let verification = report.verification.as_ref().unwrap();
    assert!(verification.ok);
    assert_eq!(verification.pii_leaks_found, 0);
    assert_eq!(verification.fk_orphan_edges, 0);

    let conn = Connection::open(&repro_path).unwrap();
    let customer_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM customers", [], |r| r.get(0))
        .unwrap();
    assert!(
        (4..20).contains(&customer_count),
        "expected anchor + 3 peers (+ any 2-hop neighbors) << 80 customers, got {customer_count}"
    );

    let urgent_tickets: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM support_tickets WHERE subject = 'Urgent invoice bug for customer 42'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        urgent_tickets, 1,
        "customer 42's ticket must be pulled across inferred strip_leading_zeros FK"
    );

    let c42_orders: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM orders WHERE customer_id = 42",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        c42_orders, 4,
        "all 4 orders for customer 42 must be present"
    );

    let verify_standalone = verify_twin(
        &src_url,
        &repro_path.display().to_string(),
        None,
        Some(&graph),
        30,
    )
    .unwrap();
    assert!(verify_standalone.ok);
    assert_eq!(verify_standalone.pii_leaks_found, 0);
    assert_eq!(verify_standalone.fk_orphan_edges, 0);
}

#[test]
fn twin_rejects_inplace_overwrite_and_missing_around_target() {
    let dir = tempdir().unwrap();
    let src_path = dir.path().join("prod.db");
    seed_commerce_db(&src_path).unwrap();
    let src_str = src_path.display().to_string();

    let inplace_opts = TwinOptions::new(format!("sqlite://{src_str}"), src_str.clone());
    let err = create_twin(&inplace_opts).unwrap_err();
    assert!(matches!(err, TwinError::Config { .. }));

    let mut missing_opts = TwinOptions::new(
        format!("sqlite://{src_str}"),
        dir.path().join("out.db").display().to_string(),
    );
    missing_opts.around = vec![AroundTarget::from_str("customers.id=999999").unwrap()];
    let err = create_twin(&missing_opts).unwrap_err();
    assert!(matches!(err, TwinError::TargetNotFound { .. }));
}
