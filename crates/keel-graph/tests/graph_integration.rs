use keel_graph::{
    BuildOptions, DataGraph, DatabaseSection, DiscoveryConfig, NormalizationTransform,
    ProjectConfig, ProjectContext, ProjectMeta, ProjectPaths, build_graph, config_path, graph_path,
    resolve_project_db, verify_graph,
};
use rusqlite::Connection;
use sqlkeel::analyzer::CheckConfig;
use sqlkeel::analyzer::analyze_sql_str;
use sqlkeel::cli::{DialectArg, FailOnArg};
use std::collections::HashSet;
use std::fs;
use tempfile::TempDir;

#[test]
fn build_hydrate_and_verify_sqlite_project_graph() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    fs::create_dir_all(root.join("contracts")).expect("contracts dir");
    fs::create_dir_all(root.join("queries")).expect("queries dir");
    fs::create_dir_all(root.join(".keel")).expect("keel dir");
    fs::write(
        root.join("contracts/orders.odcs.yaml"),
        "apiVersion: v3\nkind: DataContract\nschema:\n  - name: orders\n",
    )
    .expect("contract fixture");
    fs::write(root.join("queries/revenue.sql"), "SELECT * FROM orders\n").expect("sql fixture");
    fs::write(
        root.join(".keel/rules.toml"),
        "[grain]\ntable = \"orders\"\n",
    )
    .expect("rules fixture");
    fs::write(
        root.join("features.fea.toml"),
        "[spec]\nname = \"orders\"\n\n[spine]\nentity = \"customer_id\"\n",
    )
    .expect("feature fixture");
    fs::write(
        root.join("runkeel.toml"),
        "[pipeline]\nname = \"orders\"\n\n[[steps]]\nid = \"noop\"\nkind = \"shell\"\ncmd = \"true\"\n",
    )
    .expect("pipeline fixture");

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
            amount REAL
        );
        INSERT INTO customers VALUES
            ('00101','ada@example.com','reachable at ada@example.com'),
            ('00102','grace@example.com','reachable at grace@example.com'),
            ('00103','linus@example.com','reachable at linus@example.com'),
            ('00104','margaret@example.com','reachable at margaret@example.com'),
            ('00105','barbara@example.com','reachable at barbara@example.com'),
            ('00106','donald@example.com','reachable at donald@example.com');
        INSERT INTO orders VALUES
            (1,'101',120.5),(2,'102',80.0),(3,'103',25.0),
            (4,'104',10.0),(5,'105',15.0),(6,'106',20.0);",
    )
    .expect("create sqlite fixture");
    drop(conn);

    let db_url = format!("sqlite://{}", db.display());
    let opts = BuildOptions {
        min_coverage: 60.0,
        sample_limit: 100,
        pii_sample_rows: 100,
        ..BuildOptions::default()
    };
    let graph = build_graph(&db_url, root, &opts).expect("build graph");
    assert_eq!(graph.tables.len(), 2);
    assert!(
        graph.inferred_fks.iter().any(|edge| {
            edge.from_table == "orders"
                && edge.from_column == "customer_id"
                && edge.to_table == "customers"
                && edge.to_column == "customer_id"
                && edge.normalization == Some(NormalizationTransform::StripLeadingZeros)
        }),
        "missing strip_leading_zeros inferred edge: {:?}",
        graph.inferred_fks
    );
    assert!(
        graph
            .pii_columns
            .iter()
            .any(|column| column.table == "customers" && column.column == "email")
    );
    assert!(
        graph
            .pii_columns
            .iter()
            .any(|column| column.table == "customers" && column.column == "notes")
    );
    assert!(
        graph
            .artifacts
            .contracts
            .contains(&"contracts/orders.odcs.yaml".to_string())
    );
    assert!(
        graph
            .artifacts
            .sql_files
            .contains(&"queries/revenue.sql".to_string())
    );
    assert!(
        graph
            .artifacts
            .rules
            .contains(&".keel/rules.toml".to_string())
    );
    assert!(
        graph
            .artifacts
            .feature_specs
            .contains(&"features.fea.toml".to_string())
    );
    assert!(
        graph
            .artifacts
            .pipelines
            .contains(&"runkeel.toml".to_string())
    );

    let rebuilt = build_graph(&db_url, root, &opts).expect("rebuild graph");
    assert_eq!(graph.source_fingerprint, rebuilt.source_fingerprint);

    let catalog = graph.to_sql_catalog();
    assert!(catalog.resolve_table("customers").is_some());
    assert!(catalog.resolve_table("orders").is_some());
    let config = CheckConfig {
        dialect: DialectArg::Sqlite,
        select: HashSet::new(),
        ignore: HashSet::new(),
        fail_on: FailOnArg::Error,
        max_diagnostics: 100,
    };
    let diagnostics = analyze_sql_str(
        "hallucination.sql",
        "SELECT definitely_missing_column FROM customers",
        &catalog,
        &config,
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SK_UNKNOWN_COLUMN"),
        "expected hallucinated column diagnostic: {diagnostics:?}"
    );

    let mask_config = graph.to_mask_config();
    assert_eq!(
        mask_config.resolve_strategy("customers", "email"),
        Some(maskkeel::engine::MaskStrategy::Email)
    );
    assert_eq!(
        mask_config.resolve_strategy("customers", "notes"),
        Some(maskkeel::engine::MaskStrategy::TextRedact)
    );
    assert!(graph.render_mask_toml().contains("email"));
    assert_eq!(graph.primary_key_for("customers"), vec!["customer_id"]);

    let warnings = graph.check_sql_normalization_hints(
        "SELECT * FROM orders o JOIN customers c ON o.customer_id = c.customer_id",
    );
    assert_eq!(warnings.len(), 1, "warnings: {warnings:?}");
    assert_eq!(
        warnings[0].normalization,
        NormalizationTransform::StripLeadingZeros
    );
    let normalized_warnings = graph.check_sql_normalization_hints(
        "SELECT * FROM orders o JOIN customers c ON LTRIM(o.customer_id, '0') = LTRIM(c.customer_id, '0')",
    );
    assert!(normalized_warnings.is_empty());
    let parenthesized_warnings = graph.check_sql_normalization_hints(
        "SELECT * FROM orders o JOIN customers c ON (o.customer_id = c.customer_id)",
    );
    assert_eq!(parenthesized_warnings.len(), 1);
    let cte_warnings = graph.check_sql_normalization_hints(
        "WITH joined AS (SELECT o.order_id FROM orders o JOIN customers c ON (o.customer_id = c.customer_id)) SELECT order_id FROM joined",
    );
    assert_eq!(cte_warnings.len(), 1);

    let conn = Connection::open(&db).expect("reopen sqlite");
    conn.execute_batch(
        "ALTER TABLE customers DROP COLUMN notes;
         CREATE TABLE invoices (invoice_id INTEGER PRIMARY KEY, amount REAL);",
    )
    .expect("mutate sqlite fixture");
    drop(conn);
    let report = verify_graph(&graph, &db_url, root, &opts, true, false).expect("verify graph");
    assert!(!report.ok);
    assert!(report.fingerprint_changed);
    assert!(report.breaking_change_count >= 1);
    assert!(
        report
            .diff
            .changes
            .iter()
            .any(|change| change.code == "D005_COLUMN_REMOVED"
                && change.column.as_deref() == Some("notes")),
        "missing exact breaking column removal: {:?}",
        report.diff.changes
    );
    assert!(
        report
            .added_tables
            .iter()
            .any(|table| table.ends_with("invoices"))
    );
}

#[test]
fn project_config_and_context_roundtrip_from_nested_directory() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    let db_path = root.join("app.db");
    let conn = Connection::open(&db_path).expect("open sqlite");
    conn.execute_batch(
        "CREATE TABLE customers (id INTEGER PRIMARY KEY, email TEXT NOT NULL);
         INSERT INTO customers VALUES (1, 'a@example.test'), (2, 'b@example.test');",
    )
    .expect("seed db");
    drop(conn);

    let db_url = format!("sqlite://{}", db_path.display());
    let cfg = ProjectConfig {
        project: ProjectMeta {
            name: "demo".to_string(),
        },
        database: DatabaseSection {
            url: db_url.clone(),
            include_schemas: Vec::new(),
            exclude_schemas: Vec::new(),
            include_views: false,
            timeout_secs: 30,
        },
        discovery: DiscoveryConfig::default(),
        paths: ProjectPaths::default(),
    };
    let cfg_file = config_path(root);
    cfg.save(&cfg_file).expect("save config");

    let graph = build_graph(&db_url, root, &BuildOptions::default()).expect("build graph");
    let gfile = graph_path(root);
    graph.save(&gfile).expect("save graph");
    let reloaded = DataGraph::load(&gfile).expect("load graph");
    assert_eq!(reloaded.source_fingerprint, graph.source_fingerprint);
    assert_eq!(
        reloaded.primary_key_for("customers"),
        vec!["id".to_string()]
    );

    let nested = root.join("queries/analytics");
    fs::create_dir_all(&nested).expect("nested dir");
    fs::write(root.join(".keel/mask.toml"), reloaded.render_mask_toml()).expect("write mask");
    fs::write(root.join(".keel/rules.toml"), "assertions = []\n").expect("write rules");

    let ctx = ProjectContext::discover(&nested)
        .expect("discover")
        .expect("some context");
    assert_eq!(ctx.db_url(), Some(db_url.as_str()));
    assert!(ctx.mask_config_file().is_some());
    assert!(ctx.rules_file().is_some());
    assert_eq!(resolve_project_db(&nested), Some(db_url));
}
