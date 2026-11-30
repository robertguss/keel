use crate::error::TwinError;
use keel_graph::NormalizationTransform;
use native_tls::TlsConnector;
use postgres::{Client as PgClient, NoTls};
use postgres_native_tls::MakeTlsConnector;
use rusqlite::{
    Connection as SqliteConn, OpenFlags, params_from_iter,
    types::{Value as SqlVal, ValueRef},
};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use url::Url;

#[derive(Debug, Clone)]
pub enum CellValue {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl CellValue {
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn as_key_string(&self) -> Option<String> {
        match self {
            Self::Null | Self::Blob(_) => None,
            Self::Integer(v) => Some(v.to_string()),
            Self::Real(v) => Some(format!("{v}")),
            Self::Text(s) => {
                if s.trim().is_empty() {
                    None
                } else {
                    Some(s.clone())
                }
            }
        }
    }

    pub fn as_display_string(&self) -> Option<String> {
        match self {
            Self::Null | Self::Blob(_) => None,
            Self::Integer(v) => Some(v.to_string()),
            Self::Real(v) => Some(format!("{v}")),
            Self::Text(s) => Some(s.clone()),
        }
    }

    pub fn as_f64(&self, allow_text_parse: bool) -> Option<f64> {
        match self {
            Self::Integer(v) => Some(*v as f64),
            Self::Real(v) if v.is_finite() => Some(*v),
            Self::Text(s) if allow_text_parse => s
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|parsed| parsed.is_finite()),
            _ => None,
        }
    }

    pub fn to_sql_value(&self) -> SqlVal {
        match self {
            Self::Null => SqlVal::Null,
            Self::Integer(v) => SqlVal::Integer(*v),
            Self::Real(v) => SqlVal::Real(*v),
            Self::Text(s) => SqlVal::Text(s.clone()),
            Self::Blob(b) => SqlVal::Blob(b.clone()),
        }
    }
}

pub fn normalize_key(raw: &str, transform: Option<&NormalizationTransform>) -> String {
    match transform {
        Some(NormalizationTransform::StripLeadingZeros) => {
            let trimmed = raw.trim();
            if let Some(rest) = trimmed.strip_prefix('-') {
                let stripped = rest.trim_start_matches('0');
                if stripped.is_empty() {
                    "0".to_string()
                } else {
                    format!("-{stripped}")
                }
            } else {
                let stripped = trimmed.trim_start_matches('0');
                if stripped.is_empty() {
                    "0".to_string()
                } else {
                    stripped.to_string()
                }
            }
        }
        Some(NormalizationTransform::LowercaseTrim) => raw.trim().to_ascii_lowercase(),
        None | Some(NormalizationTransform::Custom(_)) => raw.trim().to_string(),
    }
}

#[derive(Debug, Clone)]
pub struct ColumnDef {
    pub name: String,
    pub data_type: String,
    pub is_integer: bool,
    pub is_numeric: bool,
    pub nullable: bool,
}

#[derive(Debug, Clone)]
pub struct TableSchemaDef {
    pub name: String,
    pub ddl: String,
    pub columns: Vec<ColumnDef>,
    pub primary_key: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct LoadedTable {
    pub schema: TableSchemaDef,
    pub rows: Vec<Vec<CellValue>>,
}

impl LoadedTable {
    pub fn column_index(&self, col_name: &str) -> Option<usize> {
        self.schema
            .columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(col_name))
    }
}

#[derive(Debug, Clone)]
pub struct LoadedDatabase {
    pub engine: String,
    pub tables: BTreeMap<String, LoadedTable>,
    pub index_ddls: Vec<String>,
}

impl LoadedDatabase {
    pub fn resolve_table_key(&self, needle: &str) -> Option<String> {
        if self.tables.contains_key(needle) {
            return Some(needle.to_string());
        }
        let lower = needle.to_ascii_lowercase();
        if let Some(exact) = self
            .tables
            .keys()
            .find(|name| name.to_ascii_lowercase() == lower)
        {
            return Some(exact.clone());
        }
        let bare = lower.rsplit_once('.').map_or(lower.as_str(), |(_, b)| b);
        self.tables
            .keys()
            .find(|name| {
                let n = name.to_ascii_lowercase();
                n == bare || n.rsplit_once('.').is_some_and(|(_, b)| b == bare)
            })
            .cloned()
    }
}

pub fn qid(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

pub fn is_pg(spec: &str) -> bool {
    let lower = spec.to_ascii_lowercase();
    lower.starts_with("postgres://")
        || lower.starts_with("postgresql://")
        || lower.starts_with("pg://")
}

pub fn sqlite_path(spec: &str) -> &str {
    spec.strip_prefix("sqlite://").unwrap_or(spec)
}

pub fn validate_target_path(source: &str, output: &str) -> Result<PathBuf, TwinError> {
    if is_pg(output) {
        return Err(TwinError::config(
            format!(
                "Unsupported twin output `{output}`: PostgreSQL targets are not supported by `keel twin`"
            ),
            "Pass a local SQLite path such as `--out twin.db` (or use `keel mask mask` for Postgres-to-Postgres mirroring).",
        ));
    }
    let out_raw = sqlite_path(output).trim();
    if out_raw.is_empty() {
        return Err(TwinError::config(
            "Missing --out path for twin database",
            "Pass `--out twin.db`.",
        ));
    }
    let out_path = PathBuf::from(out_raw);
    if !is_pg(source) {
        let src_path = PathBuf::from(sqlite_path(source));
        if same_target_path(&src_path, &out_path) {
            return Err(TwinError::config(
                format!(
                    "Refusing in-place overwrite: source `{source}` and output `{output}` point to the same file"
                ),
                "Choose a distinct `--out` path such as `--out twin.db`.",
            ));
        }
    }
    Ok(out_path)
}

fn same_target_path(a: &Path, b: &Path) -> bool {
    let norm_a = normalize_path_for_compare(a);
    let norm_b = normalize_path_for_compare(b);
    norm_a == norm_b
}

fn normalize_path_for_compare(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    if let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name())
        && let Ok(canon_parent) = std::fs::canonicalize(parent)
    {
        return canon_parent.join(name);
    }
    absolute
}

pub fn load_source_database(
    source: &str,
    include_schemas: &[String],
    exclude_schemas: &[String],
) -> Result<LoadedDatabase, TwinError> {
    if is_pg(source) {
        load_postgres_database(source, include_schemas, exclude_schemas)
    } else {
        load_sqlite_database(source)
    }
}

pub fn load_sqlite_database(source: &str) -> Result<LoadedDatabase, TwinError> {
    let path = sqlite_path(source);
    let conn = SqliteConn::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| TwinError::db(format!("SQLite open failed for `{path}`: {error}")))?;

    let mut ddl_stmt = conn
        .prepare(
            "SELECT name, sql FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND sql IS NOT NULL ORDER BY name",
        )
        .map_err(|error| TwinError::db(error.to_string()))?;
    let table_ddls: Vec<(String, String)> = ddl_stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| TwinError::db(error.to_string()))?
        .filter_map(Result::ok)
        .collect();

    let mut idx_stmt = conn
        .prepare(
            "SELECT sql FROM sqlite_master WHERE type='index' AND sql IS NOT NULL ORDER BY name",
        )
        .map_err(|error| TwinError::db(error.to_string()))?;
    let index_ddls: Vec<String> = idx_stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| TwinError::db(error.to_string()))?
        .filter_map(Result::ok)
        .collect();

    let mut tables = BTreeMap::new();
    for (name, ddl) in table_ddls {
        let mut info_stmt = conn
            .prepare(&format!("PRAGMA table_info({})", qid(&name)))
            .map_err(|error| TwinError::db(error.to_string()))?;
        let raw_cols: Vec<(String, String, bool, i64)> = info_stmt
            .query_map([], |row| {
                let col_name: String = row.get(1)?;
                let data_type: String = row.get(2)?;
                let notnull: i64 = row.get(3)?;
                let pk: i64 = row.get(5)?;
                Ok((col_name, data_type, notnull == 0, pk))
            })
            .map_err(|error| TwinError::db(error.to_string()))?
            .filter_map(Result::ok)
            .collect();

        let mut pk_cols: Vec<(i64, String)> = raw_cols
            .iter()
            .filter(|(_, _, _, pk)| *pk > 0)
            .map(|(col_name, _, _, pk)| (*pk, col_name.clone()))
            .collect();
        pk_cols.sort_by_key(|(pk, _)| *pk);
        let primary_key = pk_cols.into_iter().map(|(_, col)| col).collect();

        let columns: Vec<ColumnDef> = raw_cols
            .into_iter()
            .map(|(col_name, data_type, nullable, _)| {
                let upper = data_type.to_ascii_uppercase();
                let is_integer = upper.contains("INT");
                let is_numeric = is_integer
                    || upper.contains("REAL")
                    || upper.contains("FLOA")
                    || upper.contains("DOUB")
                    || upper.contains("NUM")
                    || upper.contains("DEC");
                ColumnDef {
                    name: col_name,
                    data_type,
                    is_integer,
                    is_numeric,
                    nullable,
                }
            })
            .collect();

        let col_list = columns
            .iter()
            .map(|column| qid(&column.name))
            .collect::<Vec<_>>()
            .join(", ");
        let mut sel_stmt = conn
            .prepare(&format!("SELECT {col_list} FROM {}", qid(&name)))
            .map_err(|error| TwinError::db(error.to_string()))?;
        let col_count = columns.len();
        let mut rows = Vec::new();
        let mut raw_rows = sel_stmt
            .query([])
            .map_err(|error| TwinError::db(error.to_string()))?;
        while let Some(row) = raw_rows
            .next()
            .map_err(|error| TwinError::db(error.to_string()))?
        {
            let mut vals = Vec::with_capacity(col_count);
            for idx in 0..col_count {
                let cell = match row
                    .get_ref(idx)
                    .map_err(|error| TwinError::db(error.to_string()))?
                {
                    ValueRef::Null => CellValue::Null,
                    ValueRef::Integer(v) => CellValue::Integer(v),
                    ValueRef::Real(v) => CellValue::Real(v),
                    ValueRef::Text(bytes) => {
                        CellValue::Text(String::from_utf8_lossy(bytes).into_owned())
                    }
                    ValueRef::Blob(bytes) => CellValue::Blob(bytes.to_vec()),
                };
                vals.push(cell);
            }
            rows.push(vals);
        }

        tables.insert(
            name.clone(),
            LoadedTable {
                schema: TableSchemaDef {
                    name,
                    ddl,
                    columns,
                    primary_key,
                },
                rows,
            },
        );
    }

    Ok(LoadedDatabase {
        engine: "sqlite".to_string(),
        tables,
        index_ddls,
    })
}

fn connect_postgres(db_url: &str) -> Result<PgClient, TwinError> {
    let normalized = if let Some(rest) = db_url.strip_prefix("pg://") {
        format!("postgres://{rest}")
    } else {
        db_url.to_string()
    };
    let parsed = Url::parse(&normalized).map_err(|error| {
        TwinError::config(
            format!("Invalid PostgreSQL URL: {error}"),
            "Use `postgres://user:pass@host:5432/dbname`.",
        )
    })?;
    let sslmode = parsed
        .query_pairs()
        .find(|(k, _)| k.eq_ignore_ascii_case("sslmode"))
        .map(|(_, v)| v.to_string())
        .unwrap_or_default();
    let host = parsed.host_str().unwrap_or("localhost");
    let is_local = host == "localhost" || host == "127.0.0.1" || host == "::1";
    let use_tls = match sslmode.as_str() {
        "disable" => false,
        "require" | "verify-ca" | "verify-full" => true,
        _ => !is_local,
    };
    if use_tls {
        let mut builder = TlsConnector::builder();
        if sslmode == "require" || sslmode.is_empty() {
            builder.danger_accept_invalid_certs(true);
        }
        let connector = builder
            .build()
            .map_err(|error| TwinError::db(format!("TLS error: {error}")))?;
        PgClient::connect(&normalized, MakeTlsConnector::new(connector))
            .map_err(|error| TwinError::db(format!("Postgres connect error: {error}")))
    } else {
        PgClient::connect(&normalized, NoTls)
            .map_err(|error| TwinError::db(format!("Postgres connect error: {error}")))
    }
}

fn load_postgres_database(
    db_url: &str,
    include_schemas: &[String],
    exclude_schemas: &[String],
) -> Result<LoadedDatabase, TwinError> {
    let mut client = connect_postgres(db_url)?;
    let rows = client
        .query(
            "SELECT table_schema, table_name FROM information_schema.tables \
             WHERE table_type = 'BASE TABLE' \
               AND table_schema NOT IN ('pg_catalog', 'information_schema') \
             ORDER BY table_schema, table_name",
            &[],
        )
        .map_err(|error| TwinError::db(error.to_string()))?;

    let mut table_pairs: Vec<(String, String)> = Vec::new();
    for row in rows {
        let schema: String = row.get(0);
        let table: String = row.get(1);
        if !include_schemas.is_empty()
            && !include_schemas
                .iter()
                .any(|inc| inc.eq_ignore_ascii_case(&schema))
        {
            continue;
        }
        if exclude_schemas
            .iter()
            .any(|exc| exc.eq_ignore_ascii_case(&schema))
        {
            continue;
        }
        table_pairs.push((schema, table));
    }

    let distinct_schemas: std::collections::BTreeSet<&str> =
        table_pairs.iter().map(|(s, _)| s.as_str()).collect();
    let multi_schema = distinct_schemas.len() > 1
        || distinct_schemas
            .iter()
            .any(|schema| !schema.eq_ignore_ascii_case("public"));

    let mut pk_map: HashMap<(String, String), Vec<String>> = HashMap::new();
    let pk_rows = client
        .query(
            "SELECT tc.table_schema, tc.table_name, kcu.column_name \
             FROM information_schema.table_constraints tc \
             JOIN information_schema.key_column_usage kcu \
               ON tc.constraint_name = kcu.constraint_name \
              AND tc.table_schema = kcu.table_schema \
             WHERE tc.constraint_type = 'PRIMARY KEY' \
             ORDER BY tc.table_schema, tc.table_name, kcu.ordinal_position",
            &[],
        )
        .map_err(|error| TwinError::db(error.to_string()))?;
    for row in pk_rows {
        let schema: String = row.get(0);
        let table: String = row.get(1);
        let col: String = row.get(2);
        pk_map.entry((schema, table)).or_default().push(col);
    }

    let mut tables = BTreeMap::new();
    for (schema, table) in table_pairs {
        let col_rows = client
            .query(
                "SELECT column_name, data_type, is_nullable \
                 FROM information_schema.columns \
                 WHERE table_schema = $1 AND table_name = $2 \
                 ORDER BY ordinal_position",
                &[&schema, &table],
            )
            .map_err(|error| TwinError::db(error.to_string()))?;

        let columns: Vec<ColumnDef> = col_rows
            .into_iter()
            .map(|row| {
                let col_name: String = row.get(0);
                let data_type: String = row.get(1);
                let is_nullable: String = row.get(2);
                let lower = data_type.to_ascii_lowercase();
                let is_integer = lower.contains("int") || lower == "serial" || lower == "bigserial";
                let is_numeric = is_integer
                    || lower.contains("numeric")
                    || lower.contains("decimal")
                    || lower.contains("double")
                    || lower.contains("real")
                    || lower.contains("float");
                ColumnDef {
                    name: col_name,
                    data_type,
                    is_integer,
                    is_numeric,
                    nullable: is_nullable.eq_ignore_ascii_case("YES"),
                }
            })
            .collect();

        let local_name = if multi_schema {
            format!("{schema}.{table}")
        } else {
            table.clone()
        };
        let primary_key = pk_map
            .get(&(schema.clone(), table.clone()))
            .cloned()
            .unwrap_or_default();
        let ddl = synthesize_sqlite_ddl(&local_name, &columns, &primary_key);

        let select_exprs = columns
            .iter()
            .map(|column| format!("{}::text", qid(&column.name)))
            .collect::<Vec<_>>()
            .join(", ");
        let query = format!(
            "SELECT {select_exprs} FROM {}.{}",
            qid(&schema),
            qid(&table)
        );
        let data_rows = client
            .query(&query, &[])
            .map_err(|error| TwinError::db(error.to_string()))?;

        let mut loaded_rows = Vec::with_capacity(data_rows.len());
        for row in data_rows {
            let mut vals = Vec::with_capacity(columns.len());
            for (idx, col) in columns.iter().enumerate() {
                let raw: Option<String> = row.get(idx);
                let cell = match raw {
                    None => CellValue::Null,
                    Some(text) => {
                        if col.is_integer {
                            text.trim()
                                .parse::<i64>()
                                .map(CellValue::Integer)
                                .unwrap_or(CellValue::Text(text))
                        } else if col.is_numeric {
                            text.trim()
                                .parse::<f64>()
                                .ok()
                                .filter(|v| v.is_finite())
                                .map(CellValue::Real)
                                .unwrap_or(CellValue::Text(text))
                        } else {
                            CellValue::Text(text)
                        }
                    }
                };
                vals.push(cell);
            }
            loaded_rows.push(vals);
        }

        tables.insert(
            local_name.clone(),
            LoadedTable {
                schema: TableSchemaDef {
                    name: local_name,
                    ddl,
                    columns,
                    primary_key,
                },
                rows: loaded_rows,
            },
        );
    }

    Ok(LoadedDatabase {
        engine: "postgres".to_string(),
        tables,
        index_ddls: Vec::new(),
    })
}

fn synthesize_sqlite_ddl(name: &str, columns: &[ColumnDef], primary_key: &[String]) -> String {
    let mut defs: Vec<String> = columns
        .iter()
        .map(|column| {
            let sqlite_type = if column.is_integer {
                "INTEGER"
            } else if column.is_numeric {
                "REAL"
            } else if column.data_type.eq_ignore_ascii_case("bytea") {
                "BLOB"
            } else {
                "TEXT"
            };
            format!("{} {sqlite_type}", qid(&column.name))
        })
        .collect();
    if !primary_key.is_empty() {
        let pk_cols = primary_key
            .iter()
            .map(|col| qid(col))
            .collect::<Vec<_>>()
            .join(", ");
        defs.push(format!("PRIMARY KEY ({pk_cols})"));
    }
    format!("CREATE TABLE {} ({})", qid(name), defs.join(", "))
}

pub fn write_sqlite_twin(
    out_path: &Path,
    ordered_tables: &[String],
    tables: &BTreeMap<String, TableSchemaDef>,
    rows_by_table: &BTreeMap<String, Vec<Vec<CellValue>>>,
    index_ddls: &[String],
) -> Result<(), TwinError> {
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|source| TwinError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    if out_path.exists() {
        std::fs::remove_file(out_path).map_err(|source| TwinError::Io {
            path: out_path.to_path_buf(),
            source,
        })?;
    }

    let mut conn = SqliteConn::open(out_path).map_err(|error| {
        TwinError::db(format!(
            "SQLite create failed for `{}`: {error}",
            out_path.display()
        ))
    })?;
    conn.execute_batch("PRAGMA foreign_keys = OFF; PRAGMA journal_mode = WAL;")
        .map_err(|error| TwinError::db(error.to_string()))?;

    for table_name in ordered_tables {
        if let Some(schema) = tables.get(table_name) {
            conn.execute(&schema.ddl, []).map_err(|error| {
                TwinError::db(format!("Failed creating table `{table_name}`: {error}"))
            })?;
        }
    }

    let tx = conn
        .transaction()
        .map_err(|error| TwinError::db(error.to_string()))?;
    for table_name in ordered_tables {
        let Some(schema) = tables.get(table_name) else {
            continue;
        };
        let Some(rows) = rows_by_table.get(table_name) else {
            continue;
        };
        if rows.is_empty() || schema.columns.is_empty() {
            continue;
        }
        let col_list = schema
            .columns
            .iter()
            .map(|col| qid(&col.name))
            .collect::<Vec<_>>()
            .join(", ");
        let placeholders = vec!["?"; schema.columns.len()].join(", ");
        let insert_sql = format!(
            "INSERT INTO {} ({col_list}) VALUES ({placeholders})",
            qid(table_name)
        );
        let mut stmt = tx
            .prepare(&insert_sql)
            .map_err(|error| TwinError::db(error.to_string()))?;
        for row in rows {
            let params: Vec<SqlVal> = row.iter().map(CellValue::to_sql_value).collect();
            stmt.execute(params_from_iter(params.iter()))
                .map_err(|error| {
                    TwinError::db(format!("Insert failed on `{table_name}`: {error}"))
                })?;
        }
    }
    tx.commit()
        .map_err(|error| TwinError::db(error.to_string()))?;

    for idx_sql in index_ddls {
        let _ = conn.execute(idx_sql, []);
    }

    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|error| TwinError::db(error.to_string()))?;
    if !integrity.eq_ignore_ascii_case("ok") {
        return Err(TwinError::db(format!(
            "SQLite twin failed integrity_check: {integrity}"
        )));
    }
    Ok(())
}
