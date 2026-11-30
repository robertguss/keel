use arrow_array::{Int64Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema};
use keel_query::{QueryError, QueryOptions, QuerySession, SourceBinding, export_result, run_query};
use parquet::arrow::ArrowWriter;
use rusqlite::Connection;
use rust_xlsxwriter::Workbook;
use std::fs::File;
use std::sync::Arc;
use tempfile::tempdir;

#[test]
fn federates_csv_parquet_xlsx_and_sqlite_in_one_sql_query() {
    let dir = tempdir().unwrap();

    let csv_path = dir.path().join("customers.csv");
    std::fs::write(&csv_path, "id,name,plan_id\n1,Alice,10\n2,Bob,20\n").unwrap();

    let pq_path = dir.path().join("orders.parquet");
    let schema = Arc::new(Schema::new(vec![
        Field::new("order_id", DataType::Int64, false),
        Field::new("customer_id", DataType::Int64, false),
        Field::new("amount", DataType::Int64, false),
        Field::new("tier", DataType::Utf8, false),
    ]));
    let batch = RecordBatch::try_new(
        schema.clone(),
        vec![
            Arc::new(Int64Array::from(vec![100, 101, 102])),
            Arc::new(Int64Array::from(vec![1, 1, 2])),
            Arc::new(Int64Array::from(vec![500, 700, 300])),
            Arc::new(StringArray::from(vec!["gold", "gold", "silver"])),
        ],
    )
    .unwrap();
    let pq_file = File::create(&pq_path).unwrap();
    let mut writer = ArrowWriter::try_new(pq_file, schema, None).unwrap();
    writer.write(&batch).unwrap();
    writer.close().unwrap();

    let xlsx_path = dir.path().join("discounts.xlsx");
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Discounts").unwrap();
    ws.write_string(0, 0, "tier").unwrap();
    ws.write_string(0, 1, "discount_pct").unwrap();
    ws.write_string(1, 0, "gold").unwrap();
    ws.write_number(1, 1, 10).unwrap();
    ws.write_string(2, 0, "silver").unwrap();
    ws.write_number(2, 1, 5).unwrap();
    wb.save(&xlsx_path).unwrap();

    let db_path = dir.path().join("plans.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE plans (id INTEGER PRIMARY KEY, plan_name TEXT NOT NULL);
         INSERT INTO plans VALUES (10, 'Enterprise'), (20, 'Starter');",
    )
    .unwrap();
    drop(conn);

    let mut opts = QueryOptions::new(
        "SELECT c.name, p.plan_name, SUM(o.amount) AS gross, MAX(d.discount_pct) AS discount_pct \
         FROM customers c \
         JOIN orders o ON o.customer_id = c.id \
         JOIN discounts d ON d.tier = o.tier \
         JOIN plans p ON p.id = c.plan_id \
         GROUP BY c.name, p.plan_name \
         ORDER BY gross DESC",
    );
    opts.sources = vec![
        SourceBinding {
            alias: Some("customers".to_string()),
            spec: csv_path.display().to_string(),
        },
        SourceBinding {
            alias: Some("orders".to_string()),
            spec: pq_path.display().to_string(),
        },
        SourceBinding {
            alias: Some("discounts".to_string()),
            spec: format!("{}#Discounts", xlsx_path.display()),
        },
        SourceBinding {
            alias: None,
            spec: db_path.display().to_string(),
        },
    ];

    let res = run_query(&opts).unwrap();
    assert!(res.ok);
    assert_eq!(res.row_count, 2);
    assert_eq!(res.rows[0]["name"], "Alice");
    assert_eq!(res.rows[0]["plan_name"], "Enterprise");
    assert_eq!(res.rows[0]["gross"], 1200);
    assert_eq!(res.rows[0]["discount_pct"], 10);
    assert_eq!(res.rows[1]["name"], "Bob");
    assert_eq!(res.rows[1]["gross"], 300);

    let out_csv = dir.path().join("out.csv");
    export_result(&res, &out_csv).unwrap();
    let csv_body = std::fs::read_to_string(&out_csv).unwrap();
    assert!(csv_body.contains("Alice,Enterprise,1200,10"));

    let session = QuerySession::open(&opts.sources, 30).unwrap();
    let err = session.execute("DROP TABLE customers", None).unwrap_err();
    assert!(matches!(err, QueryError::Config { .. }));

    let snap = session.explore_snapshot(5).unwrap();
    assert!(snap.ok);
    assert_eq!(snap.tables.len(), 4);
}
