use crate::error::{LitekeelError, Result};
use indexmap::{IndexMap, IndexSet};
use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::record::Field as ParquetField;
use rusqlite::{Connection, params_from_iter, types::Value as SqlVal};
use serde::Serialize;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteMode {
    Insert,
    Replace,
    Ignore,
    Upsert,
}

#[derive(Debug, Clone)]
pub struct InsertOptions {
    pub pk: Vec<String>,
    pub mode: WriteMode,
    pub alter: bool,
    pub flatten: bool,
    pub input_format: Option<String>,
    pub batch_size: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct InsertReport {
    pub ok: bool,
    pub database: String,
    pub table: String,
    pub mode: String,
    pub rows_processed: usize,
    pub columns: Vec<String>,
    pub columns_added: Vec<String>,
    pub table_created: bool,
    pub elapsed_ms: u128,
    pub rows_per_sec: u64,
}

pub fn qid(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

pub fn ingest_into_sqlite(
    db_path: &str,
    table: &str,
    source: &str,
    opts: &InsertOptions,
) -> Result<InsertReport> {
    let t0 = Instant::now();
    if opts.mode == WriteMode::Upsert && opts.pk.is_empty() {
        return Err(LitekeelError::config(
            "`upsert` requires `--pk <col>`",
            "Pass `--pk id` (or comma-separated composite key columns) to `litekeel upsert`.",
        ));
    }

    let (columns, col_types, records) =
        read_records(source, opts.input_format.as_deref(), opts.flatten)?;
    if columns.is_empty() {
        return Err(LitekeelError::input(
            format!("No columns found in `{source}`"),
            "Ensure the input file contains at least one record or header row.",
        ));
    }

    let mut conn = Connection::open(db_path)
        .map_err(|e| LitekeelError::sqlite(e, "Verify the database path is writable."))?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;",
    )
    .map_err(|e| LitekeelError::sqlite(e, "Failed configuring SQLite pragmas."))?;

    let existing_cols = fetch_existing_columns(&conn, table)?;
    let mut table_created = false;
    let mut columns_added = Vec::new();

    if existing_cols.is_empty() {
        let mut defs: Vec<String> = columns
            .iter()
            .map(|c| {
                let ty = col_types.get(c).map(|s| s.as_str()).unwrap_or("TEXT");
                format!("{} {ty}", qid(c))
            })
            .collect();
        if !opts.pk.is_empty() {
            let pk_list: Vec<String> = opts.pk.iter().map(|c| qid(c)).collect();
            defs.push(format!("PRIMARY KEY ({})", pk_list.join(", ")));
        }
        let ddl = format!("CREATE TABLE {} ({})", qid(table), defs.join(", "));
        conn.execute(&ddl, [])
            .map_err(|e| LitekeelError::sqlite(e, "Check column names and primary key columns."))?;
        table_created = true;
    } else {
        let existing_set: std::collections::HashSet<String> = existing_cols
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let missing: Vec<&String> = columns
            .iter()
            .filter(|c| !existing_set.contains(&c.to_ascii_lowercase()))
            .collect();
        if !missing.is_empty() {
            if !opts.alter {
                let names: Vec<&str> = missing.iter().map(|s| s.as_str()).collect();
                return Err(LitekeelError::sqlite(
                    format!("Table `{table}` is missing column(s): {}", names.join(", ")),
                    "Re-run with `--alter` to automatically add new columns to the table.",
                ));
            }
            for col in missing {
                let ty = col_types.get(col).map(|s| s.as_str()).unwrap_or("TEXT");
                let ddl = format!("ALTER TABLE {} ADD COLUMN {} {ty}", qid(table), qid(col));
                conn.execute(&ddl, [])
                    .map_err(|e| LitekeelError::sqlite(e, "Failed adding column with --alter."))?;
                columns_added.push(col.clone());
            }
        }
    }

    // Build parameterized INSERT / UPSERT statement
    let col_list: Vec<String> = columns.iter().map(|c| qid(c)).collect();
    let placeholders: Vec<&str> = vec!["?"; columns.len()];
    let insert_sql = match opts.mode {
        WriteMode::Insert => format!(
            "INSERT INTO {} ({}) VALUES ({})",
            qid(table),
            col_list.join(", "),
            placeholders.join(", ")
        ),
        WriteMode::Replace => format!(
            "INSERT OR REPLACE INTO {} ({}) VALUES ({})",
            qid(table),
            col_list.join(", "),
            placeholders.join(", ")
        ),
        WriteMode::Ignore => format!(
            "INSERT OR IGNORE INTO {} ({}) VALUES ({})",
            qid(table),
            col_list.join(", "),
            placeholders.join(", ")
        ),
        WriteMode::Upsert => {
            let pk_list: Vec<String> = opts.pk.iter().map(|c| qid(c)).collect();
            let pk_lc: std::collections::HashSet<String> =
                opts.pk.iter().map(|c| c.to_ascii_lowercase()).collect();
            let updates: Vec<String> = columns
                .iter()
                .filter(|c| !pk_lc.contains(&c.to_ascii_lowercase()))
                .map(|c| {
                    format!(
                        "{col} = COALESCE(excluded.{col}, {tbl}.{col})",
                        col = qid(c),
                        tbl = qid(table)
                    )
                })
                .collect();
            if updates.is_empty() {
                format!(
                    "INSERT INTO {} ({}) VALUES ({}) ON CONFLICT ({}) DO NOTHING",
                    qid(table),
                    col_list.join(", "),
                    placeholders.join(", "),
                    pk_list.join(", ")
                )
            } else {
                format!(
                    "INSERT INTO {} ({}) VALUES ({}) ON CONFLICT ({}) DO UPDATE SET {}",
                    qid(table),
                    col_list.join(", "),
                    placeholders.join(", "),
                    pk_list.join(", "),
                    updates.join(", ")
                )
            }
        }
    };

    let batch = opts.batch_size.max(1);
    let total_rows = records.len();
    for chunk in records.chunks(batch) {
        let tx = conn
            .transaction()
            .map_err(|e| LitekeelError::sqlite(e, "Failed starting SQLite transaction."))?;
        {
            let mut stmt = tx.prepare(&insert_sql).map_err(|e| {
                LitekeelError::sqlite(
                    e,
                    "Verify `--pk` columns match a UNIQUE/PRIMARY KEY constraint for upsert.",
                )
            })?;
            for row in chunk {
                stmt.execute(params_from_iter(row.iter())).map_err(|e| {
                    LitekeelError::sqlite(
                        e,
                        "Use `--replace`, `--ignore`, or `litekeel upsert --pk ...` for duplicate keys.",
                    )
                })?;
            }
        }
        tx.commit()
            .map_err(|e| LitekeelError::sqlite(e, "Failed committing SQLite transaction."))?;
    }

    let elapsed_ms = t0.elapsed().as_millis();
    let rows_per_sec = if elapsed_ms == 0 {
        (total_rows as u64) * 1000
    } else {
        (total_rows as f64 / (elapsed_ms as f64 / 1000.0)).round() as u64
    };

    let mode_label = match opts.mode {
        WriteMode::Insert => "insert",
        WriteMode::Replace => "replace",
        WriteMode::Ignore => "ignore",
        WriteMode::Upsert => "upsert",
    }
    .to_string();

    Ok(InsertReport {
        ok: true,
        database: db_path.to_string(),
        table: table.to_string(),
        mode: mode_label,
        rows_processed: total_rows,
        columns,
        columns_added,
        table_created,
        elapsed_ms,
        rows_per_sec,
    })
}

fn fetch_existing_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({})", qid(table)))
        .map_err(|e| LitekeelError::sqlite(e, ""))?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| LitekeelError::sqlite(e, ""))?
        .filter_map(|r| r.ok())
        .collect();
    Ok(cols)
}

#[derive(Clone, Copy)]
struct ColAffinity {
    seen_non_null: bool,
    all_int: bool,
    all_real: bool,
}

impl Default for ColAffinity {
    fn default() -> Self {
        Self {
            seen_non_null: false,
            all_int: true,
            all_real: true,
        }
    }
}

impl ColAffinity {
    fn observe(&mut self, v: &SqlVal) {
        match v {
            SqlVal::Null => {}
            SqlVal::Integer(_) => self.seen_non_null = true,
            SqlVal::Real(_) => {
                self.seen_non_null = true;
                self.all_int = false;
            }
            SqlVal::Text(_) | SqlVal::Blob(_) => {
                self.seen_non_null = true;
                self.all_int = false;
                self.all_real = false;
            }
        }
    }

    fn sqlite_type(&self) -> &'static str {
        if !self.seen_non_null {
            "TEXT"
        } else if self.all_int {
            "INTEGER"
        } else if self.all_real {
            "REAL"
        } else {
            "TEXT"
        }
    }
}

type ParsedTable = (Vec<String>, IndexMap<String, String>, Vec<Vec<SqlVal>>);

fn detect_format(source: &str, explicit: Option<&str>) -> Result<String> {
    if let Some(f) = explicit {
        return Ok(f.to_ascii_lowercase());
    }
    if source == "-" {
        return Ok("jsonl".to_string());
    }
    let lower = source.to_ascii_lowercase();
    if lower.ends_with(".csv") {
        Ok("csv".to_string())
    } else if lower.ends_with(".tsv") {
        Ok("tsv".to_string())
    } else if lower.ends_with(".jsonl") || lower.ends_with(".ndjson") {
        Ok("jsonl".to_string())
    } else if lower.ends_with(".json") {
        Ok("json".to_string())
    } else if lower.ends_with(".parquet") || lower.ends_with(".pq") {
        Ok("parquet".to_string())
    } else {
        Err(LitekeelError::input(
            format!("Cannot infer input format for `{source}`"),
            "Pass `--input-format csv|tsv|json|jsonl|parquet` explicitly.",
        ))
    }
}

fn read_records(source: &str, explicit_fmt: Option<&str>, flatten: bool) -> Result<ParsedTable> {
    let fmt = detect_format(source, explicit_fmt)?;
    match fmt.as_str() {
        "csv" => read_delimited(source, b','),
        "tsv" => read_delimited(source, b'\t'),
        "jsonl" | "ndjson" => read_jsonl(source, flatten),
        "json" => read_json(source, flatten),
        "parquet" | "pq" => read_parquet(source),
        other => Err(LitekeelError::config(
            format!("Unsupported --input-format `{other}`"),
            "Use one of: csv, tsv, json, jsonl, parquet.",
        )),
    }
}

fn parse_csv_val(raw: &str) -> SqlVal {
    if raw.is_empty() {
        return SqlVal::Null;
    }
    let t = raw.trim();
    if t.len() != raw.len() {
        return SqlVal::Text(raw.to_string());
    }
    if t.eq_ignore_ascii_case("null") {
        return SqlVal::Null;
    }
    let uns = t.strip_prefix('-').unwrap_or(t);
    if uns.len() > 1 && uns.starts_with('0') && uns.bytes().all(|b| b.is_ascii_digit()) {
        return SqlVal::Text(raw.to_string());
    }
    if let Ok(i) = t.parse::<i64>() {
        return SqlVal::Integer(i);
    }
    if let Ok(f) = t.parse::<f64>()
        && f.is_finite()
    {
        return SqlVal::Real(f);
    }
    SqlVal::Text(raw.to_string())
}

fn read_delimited(source: &str, delim: u8) -> Result<ParsedTable> {
    let raw_bytes: Vec<u8> = if source == "-" {
        let mut buf = Vec::new();
        std::io::stdin()
            .read_to_end(&mut buf)
            .map_err(|e| LitekeelError::io(e, "stdin"))?;
        buf
    } else {
        std::fs::read(source).map_err(|e| LitekeelError::io(e, source))?
    };

    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delim)
        .flexible(true)
        .from_reader(raw_bytes.as_slice());

    let headers: Vec<String> = rdr
        .headers()
        .map_err(|e| LitekeelError::input(format!("CSV header error: {e}"), ""))?
        .iter()
        .map(|s| s.to_string())
        .collect();
    let mut affinities = vec![ColAffinity::default(); headers.len()];
    let mut rows = Vec::new();

    for rec in rdr.records() {
        let rec = rec.map_err(|e| LitekeelError::input(format!("CSV row error: {e}"), ""))?;
        let mut row = Vec::with_capacity(headers.len());
        for (i, aff) in affinities.iter_mut().enumerate() {
            let v = rec.get(i).map(parse_csv_val).unwrap_or(SqlVal::Null);
            aff.observe(&v);
            row.push(v);
        }
        rows.push(row);
    }

    let mut types = IndexMap::new();
    for (h, aff) in headers.iter().zip(affinities) {
        types.insert(h.clone(), aff.sqlite_type().to_string());
    }
    Ok((headers, types, rows))
}

fn flatten_object(
    prefix: &str,
    obj: &serde_json::Map<String, serde_json::Value>,
    out: &mut IndexMap<String, serde_json::Value>,
) {
    for (k, v) in obj {
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}_{k}")
        };
        if let serde_json::Value::Object(nested) = v {
            flatten_object(&key, nested, out);
        } else {
            out.insert(key, v.clone());
        }
    }
}

fn json_to_sql(v: &serde_json::Value) -> SqlVal {
    match v {
        serde_json::Value::Null => SqlVal::Null,
        serde_json::Value::Bool(b) => SqlVal::Integer(i64::from(*b)),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                SqlVal::Integer(i)
            } else if let Some(f) = n.as_f64() {
                SqlVal::Real(f)
            } else {
                SqlVal::Text(n.to_string())
            }
        }
        serde_json::Value::String(s) => SqlVal::Text(s.clone()),
        other => SqlVal::Text(other.to_string()),
    }
}

fn objects_to_table(
    raw_objs: Vec<serde_json::Map<String, serde_json::Value>>,
    flatten: bool,
) -> ParsedTable {
    let mut col_set: IndexSet<String> = IndexSet::new();
    let mut flattened_rows: Vec<IndexMap<String, serde_json::Value>> =
        Vec::with_capacity(raw_objs.len());

    for obj in raw_objs {
        let mut row_map = IndexMap::new();
        if flatten {
            flatten_object("", &obj, &mut row_map);
        } else {
            for (k, v) in obj {
                row_map.insert(k, v);
            }
        }
        for k in row_map.keys() {
            col_set.insert(k.clone());
        }
        flattened_rows.push(row_map);
    }

    let columns: Vec<String> = col_set.into_iter().collect();
    let mut affinities = vec![ColAffinity::default(); columns.len()];
    let mut rows = Vec::with_capacity(flattened_rows.len());

    for map in flattened_rows {
        let mut row = Vec::with_capacity(columns.len());
        for (i, c) in columns.iter().enumerate() {
            let v = map.get(c).map(json_to_sql).unwrap_or(SqlVal::Null);
            affinities[i].observe(&v);
            row.push(v);
        }
        rows.push(row);
    }

    let mut types = IndexMap::new();
    for (c, aff) in columns.iter().zip(affinities) {
        types.insert(c.clone(), aff.sqlite_type().to_string());
    }
    (columns, types, rows)
}

fn read_jsonl(source: &str, flatten: bool) -> Result<ParsedTable> {
    let reader: Box<dyn BufRead> = if source == "-" {
        Box::new(BufReader::new(std::io::stdin()))
    } else {
        let f = File::open(source).map_err(|e| LitekeelError::io(e, source))?;
        Box::new(BufReader::new(f))
    };

    let mut objs = Vec::new();
    for (idx, line) in reader.lines().enumerate() {
        let line = line.map_err(|e| LitekeelError::io(e, source))?;
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let val: serde_json::Value = serde_json::from_str(t).map_err(|e| {
            LitekeelError::input(
                format!("Invalid JSON on line {}: {e}", idx + 1),
                "Ensure each non-empty line is a valid JSON object.",
            )
        })?;
        let obj = val.as_object().ok_or_else(|| {
            LitekeelError::input(
                format!("Line {} is not a JSON object", idx + 1),
                "JSONL files must contain one JSON object per line.",
            )
        })?;
        objs.push(obj.clone());
    }
    Ok(objects_to_table(objs, flatten))
}

fn read_json(source: &str, flatten: bool) -> Result<ParsedTable> {
    let raw = if source == "-" {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| LitekeelError::io(e, "stdin"))?;
        s
    } else {
        std::fs::read_to_string(source).map_err(|e| LitekeelError::io(e, source))?
    };

    let val: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
        LitekeelError::input(
            format!("Invalid JSON in `{source}`: {e}"),
            "Provide a valid JSON array of objects (or a single object).",
        )
    })?;

    let objs = match val {
        serde_json::Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for (i, item) in arr.into_iter().enumerate() {
                match item {
                    serde_json::Value::Object(m) => out.push(m),
                    _ => {
                        return Err(LitekeelError::input(
                            format!("JSON array element {i} is not an object"),
                            "Each array element must be a JSON object.",
                        ));
                    }
                }
            }
            out
        }
        serde_json::Value::Object(m) => vec![m],
        _ => {
            return Err(LitekeelError::input(
                "JSON root must be an object or array of objects",
                "Wrap records in `[...]` or use `--input-format jsonl`.",
            ));
        }
    };
    Ok(objects_to_table(objs, flatten))
}

fn read_parquet(source: &str) -> Result<ParsedTable> {
    let file = File::open(source).map_err(|e| LitekeelError::io(e, source))?;
    let reader = SerializedFileReader::new(file)
        .map_err(|e| LitekeelError::input(format!("Parquet read error: {e}"), ""))?;
    let schema = reader.metadata().file_metadata().schema_descr();
    let columns: Vec<String> = schema
        .root_schema()
        .get_fields()
        .iter()
        .map(|f| f.name().to_string())
        .collect();
    let mut affinities = vec![ColAffinity::default(); columns.len()];
    let mut rows = Vec::new();

    let iter = reader
        .get_row_iter(None)
        .map_err(|e| LitekeelError::input(format!("Parquet row iter error: {e}"), ""))?;
    for row_res in iter {
        let rec =
            row_res.map_err(|e| LitekeelError::input(format!("Parquet row error: {e}"), ""))?;
        let mut row = Vec::with_capacity(columns.len());
        for (i, (_, field)) in rec.get_column_iter().enumerate() {
            let v = match field {
                ParquetField::Null => SqlVal::Null,
                ParquetField::Bool(b) => SqlVal::Integer(i64::from(*b)),
                ParquetField::Byte(n) => SqlVal::Integer(i64::from(*n)),
                ParquetField::Short(n) => SqlVal::Integer(i64::from(*n)),
                ParquetField::Int(n) => SqlVal::Integer(i64::from(*n)),
                ParquetField::Long(n) => SqlVal::Integer(*n),
                ParquetField::UByte(n) => SqlVal::Integer(i64::from(*n)),
                ParquetField::UShort(n) => SqlVal::Integer(i64::from(*n)),
                ParquetField::UInt(n) => SqlVal::Integer(i64::from(*n)),
                ParquetField::ULong(n) => i64::try_from(*n)
                    .map(SqlVal::Integer)
                    .unwrap_or(SqlVal::Real(*n as f64)),
                ParquetField::Float(f) => SqlVal::Real(f64::from(*f)),
                ParquetField::Double(f) => SqlVal::Real(*f),
                ParquetField::Str(s) => SqlVal::Text(s.clone()),
                ParquetField::Bytes(b) => SqlVal::Blob(b.data().to_vec()),
                other => SqlVal::Text(other.to_string()),
            };
            if i < affinities.len() {
                affinities[i].observe(&v);
            }
            row.push(v);
        }
        rows.push(row);
    }

    let mut types = IndexMap::new();
    for (c, aff) in columns.iter().zip(affinities) {
        types.insert(c.clone(), aff.sqlite_type().to_string());
    }
    Ok((columns, types, rows))
}
