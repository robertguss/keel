use crate::error::{LitekeelError, Result};
use crate::ingest::qid;
use rusqlite::{Connection, OpenFlags, types::ValueRef};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize)]
pub struct TableSummary {
    pub name: String,
    pub kind: String,
    pub row_count: i64,
    pub column_count: usize,
    pub primary_key: Vec<String>,
    pub index_count: usize,
    pub fts_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub row_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct FtsReport {
    pub ok: bool,
    pub table: String,
    pub fts_table: String,
    pub columns: Vec<String>,
    pub tokenizer: String,
    pub triggers_created: bool,
    pub rows_indexed: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtractReport {
    pub ok: bool,
    pub source_table: String,
    pub lookup_table: String,
    pub fk_column: String,
    pub extracted_columns: Vec<String>,
    pub distinct_lookup_rows: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransformReport {
    pub ok: bool,
    pub table: String,
    pub columns_after: Vec<String>,
    pub rows_preserved: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ValueFreq {
    pub value: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ColumnAnalysis {
    pub table: String,
    pub column: String,
    pub total_rows: i64,
    pub null_count: i64,
    pub distinct_count: i64,
    pub min_value: Option<String>,
    pub max_value: Option<String>,
    pub most_common: Vec<ValueFreq>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OptimizeReport {
    pub ok: bool,
    pub database: String,
    pub bytes_before: u64,
    pub bytes_after: u64,
    pub bytes_saved: i64,
    pub fts_tables_optimized: usize,
}

fn open_ro(db: &str) -> Result<Connection> {
    Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| LitekeelError::sqlite(e, format!("Verify SQLite file `{db}` exists.")))
}

fn open_rw(db: &str) -> Result<Connection> {
    let conn = Connection::open(db)
        .map_err(|e| LitekeelError::sqlite(e, format!("Verify SQLite file `{db}` is writable.")))?;
    let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");
    Ok(conn)
}

pub fn list_tables(db: &str, include_views: bool) -> Result<Vec<TableSummary>> {
    let conn = open_ro(db)?;
    let filter = if include_views {
        "type IN ('table', 'view')"
    } else {
        "type = 'table'"
    };
    let sql = format!(
        "SELECT name, type FROM sqlite_master WHERE {filter} AND name NOT LIKE 'sqlite_%' ORDER BY name"
    );
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| LitekeelError::sqlite(e, ""))?;
    let raw: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| LitekeelError::sqlite(e, ""))?
        .filter_map(|r| r.ok())
        .collect();

    let all_names: HashSet<String> = raw.iter().map(|(n, _)| n.clone()).collect();
    let mut out = Vec::new();

    for (name, kind) in raw {
        // Hide internal FTS5 shadow tables from the main list
        if name.ends_with("_fts_data")
            || name.ends_with("_fts_idx")
            || name.ends_with("_fts_docsize")
            || name.ends_with("_fts_config")
            || name.ends_with("_fts_content")
        {
            continue;
        }
        let row_count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {}", qid(&name)), [], |r| {
                r.get(0)
            })
            .unwrap_or(0);

        let mut col_stmt = conn
            .prepare(&format!("PRAGMA table_info({})", qid(&name)))
            .map_err(|e| LitekeelError::sqlite(e, ""))?;
        let cols: Vec<(String, i64)> = col_stmt
            .query_map([], |r| Ok((r.get::<_, String>(1)?, r.get::<_, i64>(5)?)))
            .map_err(|e| LitekeelError::sqlite(e, ""))?
            .filter_map(|r| r.ok())
            .collect();
        let mut pk: Vec<(i64, String)> = cols
            .iter()
            .filter(|(_, p)| *p > 0)
            .map(|(n, p)| (*p, n.clone()))
            .collect();
        pk.sort_by_key(|(o, _)| *o);

        let idx_count = conn
            .prepare(&format!("PRAGMA index_list({})", qid(&name)))
            .ok()
            .and_then(|mut s| s.query_map([], |_| Ok(())).ok().map(|it| it.count()))
            .unwrap_or(0);

        let fts_enabled = all_names.contains(&format!("{name}_fts"));
        out.push(TableSummary {
            name,
            kind,
            row_count,
            column_count: cols.len(),
            primary_key: pk.into_iter().map(|(_, n)| n).collect(),
            index_count: idx_count,
            fts_enabled,
        });
    }
    Ok(out)
}

pub fn get_schema(db: &str, table: Option<&str>) -> Result<Vec<String>> {
    let conn = open_ro(db)?;
    let (sql, param): (&str, Option<&str>) = match table {
        Some(t) => (
            "SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND (tbl_name = ?1 OR name = ?1) ORDER BY type DESC, name",
            Some(t),
        ),
        None => (
            "SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY type DESC, name",
            None,
        ),
    };
    let mut stmt = conn
        .prepare(sql)
        .map_err(|e| LitekeelError::sqlite(e, ""))?;
    let ddls: Vec<String> = match param {
        Some(t) => stmt
            .query_map([t], |r| r.get::<_, String>(0))
            .map_err(|e| LitekeelError::sqlite(e, ""))?
            .filter_map(|r| r.ok())
            .collect(),
        None => stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| LitekeelError::sqlite(e, ""))?
            .filter_map(|r| r.ok())
            .collect(),
    };
    Ok(ddls)
}

pub fn run_query(db: &str, sql: &str) -> Result<QueryResult> {
    let conn = open_ro(db)?;
    let mut stmt = conn
        .prepare(sql)
        .map_err(|e| LitekeelError::sqlite(e, "Check SQL syntax and table/column names."))?;
    let columns: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let col_count = columns.len();

    let mut qrows = stmt
        .query([])
        .map_err(|e| LitekeelError::sqlite(e, "Verify query is a read-only SELECT."))?;
    let mut rows = Vec::new();
    while let Some(r) = qrows.next().map_err(|e| LitekeelError::sqlite(e, ""))? {
        let mut out = Vec::with_capacity(col_count);
        for i in 0..col_count {
            let val = match r.get_ref_unwrap(i) {
                ValueRef::Null => serde_json::Value::Null,
                ValueRef::Integer(v) => serde_json::json!(v),
                ValueRef::Real(v) => serde_json::json!(v),
                ValueRef::Text(b) => {
                    serde_json::Value::String(String::from_utf8_lossy(b).to_string())
                }
                ValueRef::Blob(b) => serde_json::Value::String(format!("<blob {}B>", b.len())),
            };
            out.push(val);
        }
        rows.push(out);
    }
    let row_count = rows.len();
    Ok(QueryResult {
        columns,
        rows,
        row_count,
    })
}

pub fn create_index(
    db: &str,
    table: &str,
    columns: &[String],
    unique: bool,
    if_not_exists: bool,
    name: Option<&str>,
) -> Result<String> {
    if columns.is_empty() {
        return Err(LitekeelError::config(
            "Provide at least one column for `create-index`",
            "Example: `litekeel create-index app.db users email --unique`",
        ));
    }
    let conn = open_rw(db)?;
    let idx_name = name
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("idx_{}_{}", table, columns.join("_")));
    let uniq_sql = if unique { "UNIQUE " } else { "" };
    let ine_sql = if if_not_exists { "IF NOT EXISTS " } else { "" };
    let cols_sql: Vec<String> = columns.iter().map(|c| qid(c)).collect();
    let ddl = format!(
        "CREATE {uniq_sql}INDEX {ine_sql}{} ON {} ({})",
        qid(&idx_name),
        qid(table),
        cols_sql.join(", ")
    );
    conn.execute(&ddl, [])
        .map_err(|e| LitekeelError::sqlite(e, "Verify table and column names exist."))?;
    Ok(idx_name)
}

pub fn enable_fts(
    db: &str,
    table: &str,
    columns: &[String],
    tokenizer: &str,
    create_triggers: bool,
    replace: bool,
) -> Result<FtsReport> {
    if columns.is_empty() {
        return Err(LitekeelError::config(
            "Provide at least one column to index with FTS5",
            "Example: `litekeel enable-fts docs.db articles title body --create-triggers`",
        ));
    }
    let mut conn = open_rw(db)?;
    let fts_table = format!("{table}_fts");
    let _ = conn.execute_batch("PRAGMA foreign_keys = OFF;");
    let tx = conn
        .transaction()
        .map_err(|e| LitekeelError::sqlite(e, ""))?;

    if replace {
        for suffix in ["ai", "ad", "au"] {
            let _ = tx.execute(
                &format!(
                    "DROP TRIGGER IF EXISTS {}",
                    qid(&format!("{table}_{suffix}"))
                ),
                [],
            );
        }
        let _ = tx.execute(&format!("DROP TABLE IF EXISTS {}", qid(&fts_table)), []);
    }

    let col_defs: Vec<String> = columns.iter().map(|c| qid(c)).collect();
    let cols_joined = col_defs.join(", ");
    let create_sql = format!(
        "CREATE VIRTUAL TABLE {} USING fts5({cols_joined}, content={}, content_rowid='rowid', tokenize='{}')",
        qid(&fts_table),
        qid(table),
        tokenizer.replace('\'', "''")
    );
    tx.execute(&create_sql, []).map_err(|e| {
        LitekeelError::sqlite(
            e,
            "Pass `--replace` to rebuild an existing FTS5 index, and verify all column names exist.",
        )
    })?;

    // Populate FTS5 index from existing content table rows!
    tx.execute(
        &format!(
            "INSERT INTO {} ({}) VALUES ('rebuild')",
            qid(&fts_table),
            qid(&fts_table)
        ),
        [],
    )
    .map_err(|e| LitekeelError::sqlite(e, "Failed populating FTS5 index."))?;

    if create_triggers {
        let new_cols: Vec<String> = columns.iter().map(|c| format!("new.{}", qid(c))).collect();
        let old_cols: Vec<String> = columns.iter().map(|c| format!("old.{}", qid(c))).collect();

        let ai = format!(
            "CREATE TRIGGER {} AFTER INSERT ON {} BEGIN
               INSERT INTO {}(rowid, {cols_joined}) VALUES (new.rowid, {});
             END;",
            qid(&format!("{table}_ai")),
            qid(table),
            qid(&fts_table),
            new_cols.join(", ")
        );
        let ad = format!(
            "CREATE TRIGGER {} AFTER DELETE ON {} BEGIN
               INSERT INTO {}({}, rowid, {cols_joined}) VALUES ('delete', old.rowid, {});
             END;",
            qid(&format!("{table}_ad")),
            qid(table),
            qid(&fts_table),
            qid(&fts_table),
            old_cols.join(", ")
        );
        let au = format!(
            "CREATE TRIGGER {} AFTER UPDATE ON {} BEGIN
               INSERT INTO {}({}, rowid, {cols_joined}) VALUES ('delete', old.rowid, {});
               INSERT INTO {}(rowid, {cols_joined}) VALUES (new.rowid, {});
             END;",
            qid(&format!("{table}_au")),
            qid(table),
            qid(&fts_table),
            qid(&fts_table),
            old_cols.join(", "),
            qid(&fts_table),
            new_cols.join(", ")
        );
        tx.execute_batch(&format!("{ai}\n{ad}\n{au}"))
            .map_err(|e| LitekeelError::sqlite(e, "Failed creating FTS5 sync triggers."))?;
    }

    let rows_indexed: i64 = tx
        .query_row(&format!("SELECT COUNT(*) FROM {}", qid(table)), [], |r| {
            r.get(0)
        })
        .unwrap_or(0);

    tx.commit().map_err(|e| LitekeelError::sqlite(e, ""))?;

    Ok(FtsReport {
        ok: true,
        table: table.to_string(),
        fts_table,
        columns: columns.to_vec(),
        tokenizer: tokenizer.to_string(),
        triggers_created: create_triggers,
        rows_indexed,
    })
}

pub fn search_fts(db: &str, table: &str, query_str: &str, limit: usize) -> Result<QueryResult> {
    let fts_table = format!("{table}_fts");
    let conn = open_ro(db)?;
    let sql = format!(
        "SELECT t.*, bm25({}) AS _rank
         FROM {} AS f
         JOIN {} AS t ON t.rowid = f.rowid
         WHERE {} MATCH ?1
         ORDER BY _rank
         LIMIT ?2",
        qid(&fts_table),
        qid(&fts_table),
        qid(table),
        qid(&fts_table)
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| {
        LitekeelError::sqlite(
            e,
            format!("Ensure FTS5 is enabled via `litekeel enable-fts {db} {table} <cols...>`."),
        )
    })?;
    let columns: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let col_count = columns.len();
    let mut qrows = stmt
        .query(rusqlite::params![query_str, limit as i64])
        .map_err(|e| LitekeelError::sqlite(e, "Check FTS5 MATCH query syntax."))?;
    let mut rows = Vec::new();
    while let Some(r) = qrows.next().map_err(|e| LitekeelError::sqlite(e, ""))? {
        let mut out = Vec::with_capacity(col_count);
        for i in 0..col_count {
            let val = match r.get_ref_unwrap(i) {
                ValueRef::Null => serde_json::Value::Null,
                ValueRef::Integer(v) => serde_json::json!(v),
                ValueRef::Real(v) => serde_json::json!(v),
                ValueRef::Text(b) => {
                    serde_json::Value::String(String::from_utf8_lossy(b).to_string())
                }
                ValueRef::Blob(b) => serde_json::Value::String(format!("<blob {}B>", b.len())),
            };
            out.push(val);
        }
        rows.push(out);
    }
    let row_count = rows.len();
    Ok(QueryResult {
        columns,
        rows,
        row_count,
    })
}

/// Normalize repeated columns out of `table` into `lookup_table` with a foreign key `fk_col`!
pub fn extract_columns(
    db: &str,
    table: &str,
    extract_cols: &[String],
    lookup_table: &str,
    fk_column: Option<&str>,
) -> Result<ExtractReport> {
    if extract_cols.is_empty() {
        return Err(LitekeelError::config(
            "Provide at least one column to extract",
            "Example: `litekeel extract app.db courses department --table departments`",
        ));
    }
    let mut conn = open_rw(db)?;
    let orig_cols = fetch_table_info(&conn, table)?;
    if orig_cols.is_empty() {
        return Err(LitekeelError::sqlite(
            format!("Table `{table}` not found"),
            "Run `litekeel tables <db>` to list existing tables.",
        ));
    }
    let fk_col = fk_column
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{lookup_table}_id"));

    let extract_set: HashSet<String> = extract_cols
        .iter()
        .map(|c| c.to_ascii_lowercase())
        .collect();
    for ec in extract_cols {
        if !orig_cols.iter().any(|c| c.name.eq_ignore_ascii_case(ec)) {
            return Err(LitekeelError::config(
                format!("Column `{ec}` not found in `{table}`"),
                "Check column names with `litekeel schema <db> <table>`.",
            ));
        }
    }

    let _ = conn.execute_batch("PRAGMA foreign_keys = OFF;");
    let tx = conn
        .transaction()
        .map_err(|e| LitekeelError::sqlite(e, ""))?;

    // 1. Create lookup table (id INTEGER PRIMARY KEY, <extracted cols>, UNIQUE(<extracted cols>))
    let lookup_col_defs: Vec<String> = extract_cols
        .iter()
        .map(|c| {
            let ty = orig_cols
                .iter()
                .find(|oc| oc.name.eq_ignore_ascii_case(c))
                .map(|oc| oc.col_type.as_str())
                .unwrap_or("TEXT");
            format!("{} {ty}", qid(c))
        })
        .collect();
    let extract_q: Vec<String> = extract_cols.iter().map(|c| qid(c)).collect();
    let create_lookup = format!(
        "CREATE TABLE IF NOT EXISTS {} (id INTEGER PRIMARY KEY, {}, UNIQUE ({}))",
        qid(lookup_table),
        lookup_col_defs.join(", "),
        extract_q.join(", ")
    );
    tx.execute(&create_lookup, [])
        .map_err(|e| LitekeelError::sqlite(e, "Failed creating lookup table."))?;

    // 2. Populate lookup table with distinct non-null tuples
    let not_null_cond: Vec<String> = extract_cols
        .iter()
        .map(|c| format!("{} IS NOT NULL", qid(c)))
        .collect();
    let pop_sql = format!(
        "INSERT OR IGNORE INTO {} ({}) SELECT DISTINCT {} FROM {} WHERE {}",
        qid(lookup_table),
        extract_q.join(", "),
        extract_q.join(", "),
        qid(table),
        not_null_cond.join(" OR ")
    );
    tx.execute(&pop_sql, [])
        .map_err(|e| LitekeelError::sqlite(e, "Failed populating lookup table."))?;

    let distinct_lookup_rows: i64 = tx
        .query_row(
            &format!("SELECT COUNT(*) FROM {}", qid(lookup_table)),
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);

    // 3. Rebuild source table replacing extracted columns with `<fk_col> INTEGER REFERENCES <lookup_table>(id)`
    let tmp_table = format!("__lk_extract_{table}");
    let mut new_defs = Vec::new();
    let mut select_exprs = Vec::new();
    let mut pk_cols = Vec::new();
    for oc in &orig_cols {
        if extract_set.contains(&oc.name.to_ascii_lowercase()) {
            continue;
        }
        let mut d = format!("{} {}", qid(&oc.name), oc.col_type);
        if oc.not_null {
            d.push_str(" NOT NULL");
        }
        if let Some(df) = &oc.default_val {
            d.push_str(&format!(" DEFAULT {df}"));
        }
        new_defs.push(d);
        select_exprs.push(format!("s.{}", qid(&oc.name)));
        if oc.pk > 0 {
            pk_cols.push((oc.pk, oc.name.clone()));
        }
    }
    new_defs.push(format!(
        "{} INTEGER REFERENCES {}(id)",
        qid(&fk_col),
        qid(lookup_table)
    ));
    select_exprs.push("l.id".to_string());

    if !pk_cols.is_empty() {
        pk_cols.sort_by_key(|(o, _)| *o);
        let pks: Vec<String> = pk_cols.into_iter().map(|(_, n)| qid(&n)).collect();
        new_defs.push(format!("PRIMARY KEY ({})", pks.join(", ")));
    }

    let create_tmp = format!("CREATE TABLE {} ({})", qid(&tmp_table), new_defs.join(", "));
    tx.execute(&create_tmp, [])
        .map_err(|e| LitekeelError::sqlite(e, "Failed creating rebuilt table."))?;

    let join_conds: Vec<String> = extract_cols
        .iter()
        .map(|c| format!("s.{} IS l.{}", qid(c), qid(c)))
        .collect();
    let copy_sql = format!(
        "INSERT INTO {} SELECT {} FROM {} s LEFT JOIN {} l ON {}",
        qid(&tmp_table),
        select_exprs.join(", "),
        qid(table),
        qid(lookup_table),
        join_conds.join(" AND ")
    );
    tx.execute(&copy_sql, [])
        .map_err(|e| LitekeelError::sqlite(e, "Failed copying rows into normalized table."))?;

    tx.execute(&format!("DROP TABLE {}", qid(table)), [])
        .map_err(|e| LitekeelError::sqlite(e, "Failed dropping original table during rebuild."))?;
    tx.execute(
        &format!("ALTER TABLE {} RENAME TO {}", qid(&tmp_table), qid(table)),
        [],
    )
    .map_err(|e| LitekeelError::sqlite(e, "Failed renaming rebuilt table."))?;

    tx.commit().map_err(|e| LitekeelError::sqlite(e, ""))?;
    let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");

    Ok(ExtractReport {
        ok: true,
        source_table: table.to_string(),
        lookup_table: lookup_table.to_string(),
        fk_column: fk_col,
        extracted_columns: extract_cols.to_vec(),
        distinct_lookup_rows,
    })
}

#[derive(Debug, Clone, Default)]
pub struct TransformOptions {
    pub renames: HashMap<String, String>,
    pub drops: HashSet<String>,
    pub types: HashMap<String, String>,
    pub not_nulls: HashSet<String>,
    pub pk: Option<Vec<String>>,
}

/// Atomic SQLite table rebuild for renaming/dropping/retyping/setting PKs & NOT NULL.
pub fn transform_table(db: &str, table: &str, opts: &TransformOptions) -> Result<TransformReport> {
    let mut conn = open_rw(db)?;
    let orig_cols = fetch_table_info(&conn, table)?;
    if orig_cols.is_empty() {
        return Err(LitekeelError::sqlite(
            format!("Table `{table}` not found"),
            "Run `litekeel tables <db>` to list existing tables.",
        ));
    }

    let tmp_table = format!("__lk_transform_{table}");
    let mut new_defs = Vec::new();
    let mut select_exprs = Vec::new();
    let mut cols_after = Vec::new();
    let mut orig_pk = Vec::new();

    for oc in &orig_cols {
        if opts.drops.contains(&oc.name) {
            continue;
        }
        let new_name = opts
            .renames
            .get(&oc.name)
            .cloned()
            .unwrap_or_else(|| oc.name.clone());
        let new_type = opts
            .types
            .get(&oc.name)
            .or_else(|| opts.types.get(&new_name))
            .cloned()
            .unwrap_or_else(|| oc.col_type.clone());
        let is_not_null =
            oc.not_null || opts.not_nulls.contains(&oc.name) || opts.not_nulls.contains(&new_name);

        let mut def = format!("{} {new_type}", qid(&new_name));
        if is_not_null {
            def.push_str(" NOT NULL");
        }
        if let Some(d) = &oc.default_val {
            def.push_str(&format!(" DEFAULT {d}"));
        }
        new_defs.push(def);

        // Cast if type explicitly changed
        if opts.types.contains_key(&oc.name) || opts.types.contains_key(&new_name) {
            select_exprs.push(format!("CAST({} AS {new_type})", qid(&oc.name)));
        } else {
            select_exprs.push(qid(&oc.name));
        }

        if oc.pk > 0 {
            orig_pk.push((oc.pk, new_name.clone()));
        }
        cols_after.push(new_name);
    }

    if cols_after.is_empty() {
        return Err(LitekeelError::config(
            "Cannot drop all columns from a table",
            "Keep at least one column.",
        ));
    }

    let final_pk: Vec<String> = if let Some(pk_override) = &opts.pk {
        pk_override.clone()
    } else {
        orig_pk.sort_by_key(|(o, _)| *o);
        orig_pk.into_iter().map(|(_, n)| n).collect()
    };
    if !final_pk.is_empty() {
        let pks: Vec<String> = final_pk.iter().map(|c| qid(c)).collect();
        new_defs.push(format!("PRIMARY KEY ({})", pks.join(", ")));
    }

    let _ = conn.execute_batch("PRAGMA foreign_keys = OFF;");
    let tx = conn
        .transaction()
        .map_err(|e| LitekeelError::sqlite(e, ""))?;

    tx.execute(
        &format!("CREATE TABLE {} ({})", qid(&tmp_table), new_defs.join(", ")),
        [],
    )
    .map_err(|e| LitekeelError::sqlite(e, "Failed creating transformed table."))?;

    let target_cols: Vec<String> = cols_after.iter().map(|c| qid(c)).collect();
    tx.execute(
        &format!(
            "INSERT INTO {} ({}) SELECT {} FROM {}",
            qid(&tmp_table),
            target_cols.join(", "),
            select_exprs.join(", "),
            qid(table)
        ),
        [],
    )
    .map_err(|e| LitekeelError::sqlite(e, "Failed copying rows during transform."))?;

    let rows_preserved: i64 = tx
        .query_row(
            &format!("SELECT COUNT(*) FROM {}", qid(&tmp_table)),
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);

    tx.execute(&format!("DROP TABLE {}", qid(table)), [])
        .map_err(|e| LitekeelError::sqlite(e, ""))?;
    tx.execute(
        &format!("ALTER TABLE {} RENAME TO {}", qid(&tmp_table), qid(table)),
        [],
    )
    .map_err(|e| LitekeelError::sqlite(e, ""))?;

    tx.commit().map_err(|e| LitekeelError::sqlite(e, ""))?;
    let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");

    Ok(TransformReport {
        ok: true,
        table: table.to_string(),
        columns_after: cols_after,
        rows_preserved,
    })
}

pub fn analyze_tables(db: &str, table_opt: Option<&str>) -> Result<Vec<ColumnAnalysis>> {
    let conn = open_ro(db)?;
    let target_tables: Vec<String> = match table_opt {
        Some(t) => vec![t.to_string()],
        None => list_tables(db, false)?
            .into_iter()
            .map(|t| t.name)
            .collect(),
    };

    let mut out = Vec::new();
    for tbl in target_tables {
        let cols = fetch_table_info(&conn, &tbl)?;
        let total_rows: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {}", qid(&tbl)), [], |r| {
                r.get(0)
            })
            .unwrap_or(0);

        for c in cols {
            let qc = qid(&c.name);
            let qt = qid(&tbl);
            let (null_count, distinct_count, min_v, max_v): (
                i64,
                i64,
                Option<String>,
                Option<String>,
            ) = conn
                .query_row(
                    &format!(
                        "SELECT SUM(CASE WHEN {qc} IS NULL THEN 1 ELSE 0 END),
                                COUNT(DISTINCT {qc}),
                                CAST(MIN({qc}) AS TEXT),
                                CAST(MAX({qc}) AS TEXT)
                         FROM {qt}"
                    ),
                    [],
                    |r| {
                        Ok((
                            r.get::<_, Option<i64>>(0)?.unwrap_or(0),
                            r.get::<_, i64>(1)?,
                            r.get::<_, Option<String>>(2)?,
                            r.get::<_, Option<String>>(3)?,
                        ))
                    },
                )
                .map_err(|e| LitekeelError::sqlite(e, ""))?;

            let mut top_stmt = conn
                .prepare(&format!(
                    "SELECT CAST({qc} AS TEXT), COUNT(*) AS c
                     FROM {qt}
                     WHERE {qc} IS NOT NULL
                     GROUP BY {qc}
                     ORDER BY c DESC, 1 ASC
                     LIMIT 5"
                ))
                .map_err(|e| LitekeelError::sqlite(e, ""))?;
            let most_common: Vec<ValueFreq> = top_stmt
                .query_map([], |r| {
                    Ok(ValueFreq {
                        value: r.get::<_, String>(0)?,
                        count: r.get::<_, i64>(1)?,
                    })
                })
                .map_err(|e| LitekeelError::sqlite(e, ""))?
                .filter_map(|r| r.ok())
                .collect();

            out.push(ColumnAnalysis {
                table: tbl.clone(),
                column: c.name,
                total_rows,
                null_count,
                distinct_count,
                min_value: min_v,
                max_value: max_v,
                most_common,
            });
        }
    }
    Ok(out)
}

pub fn optimize_db(db: &str) -> Result<OptimizeReport> {
    let bytes_before = std::fs::metadata(db).map(|m| m.len()).unwrap_or(0);
    let conn = open_rw(db)?;

    // Optimize any FTS5 virtual tables first
    let mut fts_stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND sql LIKE '%USING fts5%'")
        .map_err(|e| LitekeelError::sqlite(e, ""))?;
    let fts_tables: Vec<String> = fts_stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| LitekeelError::sqlite(e, ""))?
        .filter_map(|r| r.ok())
        .collect();
    drop(fts_stmt);

    for fts in &fts_tables {
        let _ = conn.execute(
            &format!(
                "INSERT INTO {} ({}) VALUES ('optimize')",
                qid(fts),
                qid(fts)
            ),
            [],
        );
    }

    conn.execute_batch("ANALYZE; VACUUM;")
        .map_err(|e| LitekeelError::sqlite(e, "Failed running ANALYZE / VACUUM."))?;
    drop(conn);

    let bytes_after = std::fs::metadata(db).map(|m| m.len()).unwrap_or(0);
    Ok(OptimizeReport {
        ok: true,
        database: db.to_string(),
        bytes_before,
        bytes_after,
        bytes_saved: bytes_before as i64 - bytes_after as i64,
        fts_tables_optimized: fts_tables.len(),
    })
}

struct ColMeta {
    name: String,
    col_type: String,
    not_null: bool,
    default_val: Option<String>,
    pk: i64,
}

fn fetch_table_info(conn: &Connection, table: &str) -> Result<Vec<ColMeta>> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({})", qid(table)))
        .map_err(|e| LitekeelError::sqlite(e, ""))?;
    let cols: Vec<ColMeta> = stmt
        .query_map([], |r| {
            let ty: String = r.get(2)?;
            Ok(ColMeta {
                name: r.get(1)?,
                col_type: if ty.is_empty() {
                    "TEXT".to_string()
                } else {
                    ty
                },
                not_null: r.get::<_, i64>(3)? != 0,
                default_val: r.get(4)?,
                pk: r.get(5)?,
            })
        })
        .map_err(|e| LitekeelError::sqlite(e, ""))?
        .filter_map(|r| r.ok())
        .collect();
    Ok(cols)
}
