use crate::error::QueryError;
use crate::model::{LoadedTableMeta, SourceBinding};
use indexmap::IndexSet;
use keel_twin::{TwinOptions, create_twin};
use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::record::Field as ParquetField;
use rusqlite::{
    Connection, OpenFlags, params_from_iter,
    types::{Value as SqlVal, ValueRef},
};
use sheetkeel::workbook::{CellValue as SheetCell, ReadOptions, read_sheets};
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use tempfile::NamedTempFile;

pub struct RawTable {
    pub name: String,
    pub source: String,
    pub columns: Vec<(String, String)>,
    pub rows: Vec<Vec<SqlVal>>,
}

pub fn qid(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

pub fn sanitize_ident(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "data".to_string()
    } else if trimmed.chars().next().is_some_and(|ch| ch.is_ascii_digit()) {
        format!("t_{trimmed}")
    } else {
        trimmed
    }
}

pub fn load_sources_into_sqlite(
    conn: &mut Connection,
    sources: &[SourceBinding],
    timeout_secs: u64,
) -> Result<Vec<LoadedTableMeta>, QueryError> {
    let mut loaded_tables = Vec::new();
    let mut used_names: HashSet<String> = HashSet::new();

    for binding in sources {
        let tables = load_single_binding(binding, timeout_secs)?;
        for mut table in tables {
            let mut final_name = table.name.clone();
            let mut suffix = 2usize;
            while !used_names.insert(final_name.to_ascii_lowercase()) {
                final_name = format!("{}_{suffix}", table.name);
                suffix += 1;
            }
            table.name = final_name;
            let meta = insert_raw_table(conn, &table)?;
            loaded_tables.push(meta);
        }
    }

    if loaded_tables.len() == 1 && !loaded_tables[0].table.eq_ignore_ascii_case("data") {
        let view_sql = format!(
            "CREATE TEMP VIEW {} AS SELECT * FROM {}",
            qid("data"),
            qid(&loaded_tables[0].table)
        );
        let _ = conn.execute(&view_sql, []);
    }

    Ok(loaded_tables)
}

fn insert_raw_table(
    conn: &mut Connection,
    table: &RawTable,
) -> Result<LoadedTableMeta, QueryError> {
    if table.columns.is_empty() {
        return Err(QueryError::source(format!(
            "Source `{}` yielded table `{}` with zero columns",
            table.source, table.name
        )));
    }
    let col_defs = table
        .columns
        .iter()
        .map(|(name, ty)| format!("{} {ty}", qid(name)))
        .collect::<Vec<_>>()
        .join(", ");
    let create_sql = format!("CREATE TABLE {} ({col_defs})", qid(&table.name));
    conn.execute(&create_sql, [])
        .map_err(|error| QueryError::db(format!("creating `{}`: {error}", table.name)))?;

    if !table.rows.is_empty() {
        let col_list = table
            .columns
            .iter()
            .map(|(name, _)| qid(name))
            .collect::<Vec<_>>()
            .join(", ");
        let placeholders = vec!["?"; table.columns.len()].join(", ");
        let insert_sql = format!(
            "INSERT INTO {} ({col_list}) VALUES ({placeholders})",
            qid(&table.name)
        );
        let tx = conn
            .transaction()
            .map_err(|error| QueryError::db(error.to_string()))?;
        {
            let mut stmt = tx
                .prepare(&insert_sql)
                .map_err(|error| QueryError::db(error.to_string()))?;
            for row in &table.rows {
                stmt.execute(params_from_iter(row.iter()))
                    .map_err(|error| QueryError::db(error.to_string()))?;
            }
        }
        tx.commit()
            .map_err(|error| QueryError::db(error.to_string()))?;
    }

    Ok(LoadedTableMeta {
        table: table.name.clone(),
        source: table.source.clone(),
        row_count: table.rows.len(),
        columns: table.columns.iter().map(|(c, _)| c.clone()).collect(),
    })
}

fn load_single_binding(
    binding: &SourceBinding,
    timeout_secs: u64,
) -> Result<Vec<RawTable>, QueryError> {
    let spec = binding.spec.trim();
    let lower = spec.to_ascii_lowercase();
    if lower.starts_with("postgres://")
        || lower.starts_with("postgresql://")
        || lower.starts_with("pg://")
    {
        return load_postgres_via_snapshot(spec, binding.alias.as_deref(), timeout_secs);
    }

    let (base_spec, fragment) = split_fragment(spec);
    let base_lower = base_spec.to_ascii_lowercase();

    if base_lower.starts_with("sqlite://")
        || base_lower.ends_with(".db")
        || base_lower.ends_with(".sqlite")
        || base_lower.ends_with(".sqlite3")
    {
        let path = base_spec.strip_prefix("sqlite://").unwrap_or(base_spec);
        return load_sqlite_tables(path, fragment, binding.alias.as_deref(), spec);
    }
    if base_lower.ends_with(".xlsx")
        || base_lower.ends_with(".xls")
        || base_lower.ends_with(".xlsm")
        || base_lower.ends_with(".xlsb")
        || base_lower.ends_with(".ods")
    {
        return load_spreadsheet_tables(base_spec, fragment, binding.alias.as_deref(), spec);
    }
    if base_lower.ends_with(".parquet") || base_lower.ends_with(".pq") {
        let name = binding
            .alias
            .clone()
            .unwrap_or_else(|| file_stem_ident(base_spec));
        return Ok(vec![load_parquet_table(base_spec, &name, spec)?]);
    }
    if base_lower.ends_with(".jsonl") || base_lower.ends_with(".ndjson") {
        let name = binding
            .alias
            .clone()
            .unwrap_or_else(|| file_stem_ident(base_spec));
        return Ok(vec![load_jsonl_table(base_spec, &name, spec)?]);
    }
    if base_lower.ends_with(".csv") || base_lower.ends_with(".tsv") {
        let delim = if base_lower.ends_with(".tsv") {
            b'\t'
        } else {
            b','
        };
        let name = binding
            .alias
            .clone()
            .unwrap_or_else(|| file_stem_ident(base_spec));
        return Ok(vec![load_delimited_table(base_spec, delim, &name, spec)?]);
    }

    Err(QueryError::config(
        format!("Unsupported query source `{spec}`"),
        "Use .csv, .tsv, .jsonl, .parquet, .xlsx/#sheet, .db/#table, sqlite://..., or postgres://...",
    ))
}

fn split_fragment(spec: &str) -> (&str, Option<&str>) {
    if let Some((path, frag)) = spec.rsplit_once('#')
        && !frag.is_empty()
    {
        return (path, Some(frag));
    }
    (spec, None)
}

fn file_stem_ident(path: &str) -> String {
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("data");
    sanitize_ident(stem)
}

fn load_delimited_table(
    path: &str,
    delim: u8,
    name: &str,
    source: &str,
) -> Result<RawTable, QueryError> {
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delim)
        .from_path(path)
        .map_err(|error| QueryError::source(format!("CSV open failed for `{path}`: {error}")))?;
    let headers: Vec<String> = rdr
        .headers()
        .map_err(|error| QueryError::source(error.to_string()))?
        .iter()
        .enumerate()
        .map(|(idx, header)| {
            let trimmed = header.trim();
            if trimmed.is_empty() {
                format!("col_{}", idx + 1)
            } else {
                trimmed.to_string()
            }
        })
        .collect();

    let mut raw_rows: Vec<Vec<String>> = Vec::new();
    for rec in rdr.records() {
        let rec = rec.map_err(|error| QueryError::source(error.to_string()))?;
        let mut row = Vec::with_capacity(headers.len());
        for idx in 0..headers.len() {
            row.push(rec.get(idx).unwrap_or("").to_string());
        }
        raw_rows.push(row);
    }

    let col_types = infer_string_column_types(headers.len(), &raw_rows);
    let rows = raw_rows
        .into_iter()
        .map(|raw| {
            raw.into_iter()
                .zip(col_types.iter())
                .map(|(val, ty)| parse_typed_string(&val, ty))
                .collect()
        })
        .collect();
    let columns = headers.into_iter().zip(col_types).collect();

    Ok(RawTable {
        name: name.to_string(),
        source: source.to_string(),
        columns,
        rows,
    })
}

fn infer_string_column_types(col_count: usize, rows: &[Vec<String>]) -> Vec<String> {
    let mut types = Vec::with_capacity(col_count);
    for col_idx in 0..col_count {
        let mut saw_value = false;
        let mut all_int = true;
        let mut all_real = true;
        for row in rows.iter().take(500) {
            let raw = row.get(col_idx).map(String::as_str).unwrap_or("").trim();
            if raw.is_empty() {
                continue;
            }
            saw_value = true;
            if raw.len() > 1 && raw.starts_with('0') && raw.bytes().all(|b| b.is_ascii_digit()) {
                all_int = false;
                all_real = false;
                break;
            }
            if raw.parse::<i64>().is_err() {
                all_int = false;
            }
            if raw.parse::<f64>().ok().is_none_or(|v| !v.is_finite()) {
                all_real = false;
            }
            if !all_int && !all_real {
                break;
            }
        }
        let ty = if !saw_value {
            "TEXT"
        } else if all_int {
            "INTEGER"
        } else if all_real {
            "REAL"
        } else {
            "TEXT"
        };
        types.push(ty.to_string());
    }
    types
}

fn parse_typed_string(raw: &str, sql_type: &str) -> SqlVal {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return SqlVal::Null;
    }
    match sql_type {
        "INTEGER" => trimmed
            .parse::<i64>()
            .map(SqlVal::Integer)
            .unwrap_or_else(|_| SqlVal::Text(raw.to_string())),
        "REAL" => trimmed
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(SqlVal::Real)
            .unwrap_or_else(|| SqlVal::Text(raw.to_string())),
        _ => SqlVal::Text(raw.to_string()),
    }
}

fn load_jsonl_table(path: &str, name: &str, source: &str) -> Result<RawTable, QueryError> {
    let file = File::open(path).map_err(|source_err| QueryError::Io {
        path: Path::new(path).to_path_buf(),
        source: source_err,
    })?;
    let reader = BufReader::new(file);
    let mut parsed_rows: Vec<serde_json::Map<String, serde_json::Value>> = Vec::new();
    let mut keys: IndexSet<String> = IndexSet::new();

    for line in reader.lines() {
        let line = line.map_err(|source_err| QueryError::Io {
            path: Path::new(path).to_path_buf(),
            source: source_err,
        })?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val: serde_json::Value =
            serde_json::from_str(trimmed).map_err(|error| QueryError::Parse {
                detail: format!("invalid JSONL in `{path}`: {error}"),
            })?;
        if let serde_json::Value::Object(obj) = val {
            for key in obj.keys() {
                keys.insert(key.clone());
            }
            parsed_rows.push(obj);
        }
    }

    let headers: Vec<String> = keys.into_iter().collect();
    let mut types = vec!["TEXT".to_string(); headers.len()];
    for (col_idx, col_name) in headers.iter().enumerate() {
        let mut saw_int = false;
        let mut saw_real = false;
        let mut saw_other = false;
        for row in parsed_rows.iter().take(500) {
            match row.get(col_name) {
                None | Some(serde_json::Value::Null) => {}
                Some(serde_json::Value::Number(n)) => {
                    if n.is_i64() {
                        saw_int = true;
                    } else {
                        saw_real = true;
                    }
                }
                Some(serde_json::Value::Bool(_)) => saw_int = true,
                _ => saw_other = true,
            }
        }
        if !saw_other && saw_real {
            types[col_idx] = "REAL".to_string();
        } else if !saw_other && saw_int {
            types[col_idx] = "INTEGER".to_string();
        }
    }

    let rows = parsed_rows
        .into_iter()
        .map(|obj| {
            headers
                .iter()
                .map(|col| match obj.get(col) {
                    None | Some(serde_json::Value::Null) => SqlVal::Null,
                    Some(serde_json::Value::Bool(b)) => SqlVal::Integer(i64::from(*b)),
                    Some(serde_json::Value::Number(n)) => {
                        if let Some(i) = n.as_i64() {
                            SqlVal::Integer(i)
                        } else if let Some(f) = n.as_f64() {
                            SqlVal::Real(f)
                        } else {
                            SqlVal::Text(n.to_string())
                        }
                    }
                    Some(serde_json::Value::String(s)) => SqlVal::Text(s.clone()),
                    Some(other) => SqlVal::Text(other.to_string()),
                })
                .collect()
        })
        .collect();

    Ok(RawTable {
        name: name.to_string(),
        source: source.to_string(),
        columns: headers.into_iter().zip(types).collect(),
        rows,
    })
}

fn load_parquet_table(path: &str, name: &str, source: &str) -> Result<RawTable, QueryError> {
    let file = File::open(path).map_err(|source_err| QueryError::Io {
        path: Path::new(path).to_path_buf(),
        source: source_err,
    })?;
    let reader = SerializedFileReader::new(file).map_err(|error| {
        QueryError::source(format!("Parquet open failed for `{path}`: {error}"))
    })?;
    let schema = reader.metadata().file_metadata().schema();
    let columns: Vec<(String, String)> = schema
        .get_fields()
        .iter()
        .map(|field| {
            let sql_ty = match field.get_physical_type() {
                parquet::basic::Type::BOOLEAN
                | parquet::basic::Type::INT32
                | parquet::basic::Type::INT64 => "INTEGER",
                parquet::basic::Type::FLOAT | parquet::basic::Type::DOUBLE => "REAL",
                _ => "TEXT",
            };
            (field.name().to_string(), sql_ty.to_string())
        })
        .collect();

    let row_iter = reader
        .get_row_iter(None)
        .map_err(|error| QueryError::source(error.to_string()))?;
    let mut rows = Vec::new();
    for rec in row_iter {
        let rec = rec.map_err(|error| QueryError::source(error.to_string()))?;
        let vals: Vec<SqlVal> = rec
            .get_column_iter()
            .map(|(_, field)| parquet_field_to_sql(field))
            .collect();
        rows.push(vals);
    }

    Ok(RawTable {
        name: name.to_string(),
        source: source.to_string(),
        columns,
        rows,
    })
}

fn parquet_field_to_sql(field: &ParquetField) -> SqlVal {
    match field {
        ParquetField::Null => SqlVal::Null,
        ParquetField::Bool(b) => SqlVal::Integer(i64::from(*b)),
        ParquetField::Byte(v) => SqlVal::Integer(i64::from(*v)),
        ParquetField::Short(v) => SqlVal::Integer(i64::from(*v)),
        ParquetField::Int(v) => SqlVal::Integer(i64::from(*v)),
        ParquetField::Long(v) => SqlVal::Integer(*v),
        ParquetField::UByte(v) => SqlVal::Integer(i64::from(*v)),
        ParquetField::UShort(v) => SqlVal::Integer(i64::from(*v)),
        ParquetField::UInt(v) => SqlVal::Integer(i64::from(*v)),
        ParquetField::ULong(v) => i64::try_from(*v)
            .map(SqlVal::Integer)
            .unwrap_or_else(|_| SqlVal::Text(v.to_string())),
        ParquetField::Float(v) => SqlVal::Real(f64::from(*v)),
        ParquetField::Double(v) => SqlVal::Real(*v),
        ParquetField::Str(s) => SqlVal::Text(s.clone()),
        ParquetField::Bytes(b) => SqlVal::Text(String::from_utf8_lossy(b.data()).into_owned()),
        other => SqlVal::Text(other.to_string()),
    }
}

fn load_spreadsheet_tables(
    path: &str,
    only_sheet: Option<&str>,
    alias: Option<&str>,
    source: &str,
) -> Result<Vec<RawTable>, QueryError> {
    let opts = ReadOptions {
        header_row: 1,
        clean_headers: false,
        unmerge: true,
        drop_empty_rows: true,
    };
    let sheets = read_sheets(path, only_sheet, &opts)
        .map_err(|error| QueryError::source(error.to_string()))?;
    let single = sheets.len() == 1;
    let mut out = Vec::with_capacity(sheets.len());
    for sheet in sheets {
        let name = if single {
            alias
                .map(ToString::to_string)
                .unwrap_or_else(|| sanitize_ident(&sheet.name))
        } else {
            sanitize_ident(&sheet.name)
        };
        let mut col_types = vec!["TEXT".to_string(); sheet.headers.len()];
        for (col_idx, _) in sheet.headers.iter().enumerate() {
            let mut saw_int = false;
            let mut saw_real = false;
            let mut saw_str = false;
            for row in sheet.rows.iter().take(500) {
                match row.get(col_idx) {
                    None | Some(SheetCell::Null) => {}
                    Some(SheetCell::Int(_)) | Some(SheetCell::Bool(_)) => saw_int = true,
                    Some(SheetCell::Float(_)) => saw_real = true,
                    Some(SheetCell::Str(s)) if s.trim().is_empty() => {}
                    Some(SheetCell::Str(_)) => saw_str = true,
                }
            }
            if !saw_str && saw_real {
                col_types[col_idx] = "REAL".to_string();
            } else if !saw_str && saw_int {
                col_types[col_idx] = "INTEGER".to_string();
            }
        }
        let rows = sheet
            .rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|cell| match cell {
                        SheetCell::Null => SqlVal::Null,
                        SheetCell::Bool(b) => SqlVal::Integer(i64::from(b)),
                        SheetCell::Int(i) => SqlVal::Integer(i),
                        SheetCell::Float(f) => SqlVal::Real(f),
                        SheetCell::Str(s) => {
                            if s.trim().is_empty() {
                                SqlVal::Null
                            } else {
                                SqlVal::Text(s)
                            }
                        }
                    })
                    .collect()
            })
            .collect();
        out.push(RawTable {
            name,
            source: format!("{source}#{}", sheet.name),
            columns: sheet.headers.into_iter().zip(col_types).collect(),
            rows,
        });
    }
    Ok(out)
}

fn load_sqlite_tables(
    path: &str,
    only_table: Option<&str>,
    alias: Option<&str>,
    source: &str,
) -> Result<Vec<RawTable>, QueryError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| QueryError::db(format!("SQLite open failed for `{path}`: {error}")))?;
    let mut stmt = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .map_err(|error| QueryError::db(error.to_string()))?;
    let all_tables: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| QueryError::db(error.to_string()))?
        .filter_map(Result::ok)
        .collect();

    let selected: Vec<String> = match only_table {
        Some(target) => {
            let Some(found) = all_tables
                .iter()
                .find(|name| name.eq_ignore_ascii_case(target))
            else {
                return Err(QueryError::source(format!(
                    "Table `{target}` not found in `{path}` (available: {})",
                    all_tables.join(", ")
                )));
            };
            vec![found.clone()]
        }
        None => all_tables,
    };

    let single = selected.len() == 1;
    let mut out = Vec::with_capacity(selected.len());
    for tbl in selected {
        let mut info = conn
            .prepare(&format!("PRAGMA table_info({})", qid(&tbl)))
            .map_err(|error| QueryError::db(error.to_string()))?;
        let columns: Vec<(String, String)> = info
            .query_map([], |row| {
                let cname: String = row.get(1)?;
                let dtype: String = row.get(2)?;
                Ok((
                    cname,
                    if dtype.trim().is_empty() {
                        "TEXT".to_string()
                    } else {
                        dtype
                    },
                ))
            })
            .map_err(|error| QueryError::db(error.to_string()))?
            .filter_map(Result::ok)
            .collect();
        if columns.is_empty() {
            continue;
        }
        let col_list = columns
            .iter()
            .map(|(c, _)| qid(c))
            .collect::<Vec<_>>()
            .join(", ");
        let mut sel = conn
            .prepare(&format!("SELECT {col_list} FROM {}", qid(&tbl)))
            .map_err(|error| QueryError::db(error.to_string()))?;
        let mut rows = Vec::new();
        let mut raw_rows = sel
            .query([])
            .map_err(|error| QueryError::db(error.to_string()))?;
        while let Some(row) = raw_rows
            .next()
            .map_err(|error| QueryError::db(error.to_string()))?
        {
            let mut vals = Vec::with_capacity(columns.len());
            for idx in 0..columns.len() {
                let cell = match row
                    .get_ref(idx)
                    .map_err(|error| QueryError::db(error.to_string()))?
                {
                    ValueRef::Null => SqlVal::Null,
                    ValueRef::Integer(v) => SqlVal::Integer(v),
                    ValueRef::Real(v) => SqlVal::Real(v),
                    ValueRef::Text(b) => SqlVal::Text(String::from_utf8_lossy(b).into_owned()),
                    ValueRef::Blob(b) => SqlVal::Blob(b.to_vec()),
                };
                vals.push(cell);
            }
            rows.push(vals);
        }
        let name = if single {
            alias.map_or_else(|| tbl.clone(), ToString::to_string)
        } else {
            tbl.clone()
        };
        out.push(RawTable {
            name,
            source: format!("{source}#{tbl}"),
            columns,
            rows,
        });
    }
    Ok(out)
}

fn load_postgres_via_snapshot(
    db_url: &str,
    alias: Option<&str>,
    timeout_secs: u64,
) -> Result<Vec<RawTable>, QueryError> {
    let tmp = NamedTempFile::new().map_err(|source| QueryError::Io {
        path: Path::new("<pg-query-snapshot>").to_path_buf(),
        source,
    })?;
    let tmp_path = tmp.path().display().to_string();
    let mut opts = TwinOptions::new(db_url, tmp_path.clone());
    opts.rows_per_table = Some(10_000);
    opts.auto_mask = false;
    opts.verify = false;
    opts.timeout_secs = timeout_secs;
    create_twin(&opts).map_err(|error| QueryError::db(error.to_string()))?;
    load_sqlite_tables(&tmp_path, None, alias, db_url)
}
