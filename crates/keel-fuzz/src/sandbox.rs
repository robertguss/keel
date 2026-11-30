use crate::error::FuzzError;
use keel_twin::{TwinOptions, create_twin};
use rusqlite::{
    Connection, OpenFlags, params_from_iter,
    types::{Value as SqlVal, ValueRef},
};
use std::collections::BTreeMap;
use tempfile::NamedTempFile;

#[derive(Debug, Clone)]
pub struct SandboxColumn {
    pub name: String,
    pub data_type: String,
    pub is_numeric: bool,
    pub is_primary_key: bool,
    pub nullable: bool,
}

#[derive(Debug, Clone)]
pub struct SandboxTable {
    pub name: String,
    pub columns: Vec<SandboxColumn>,
    pub rows: Vec<Vec<SqlVal>>,
}

#[derive(Debug, Clone)]
pub struct SandboxSource {
    pub tables: BTreeMap<String, SandboxTable>,
}

pub fn qid(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn is_pg(spec: &str) -> bool {
    let lower = spec.to_ascii_lowercase();
    lower.starts_with("postgres://")
        || lower.starts_with("postgresql://")
        || lower.starts_with("pg://")
}

fn sqlite_path(spec: &str) -> &str {
    spec.strip_prefix("sqlite://").unwrap_or(spec)
}

impl SandboxSource {
    pub fn load(db_spec: &str, timeout_secs: u64) -> Result<Self, FuzzError> {
        if is_pg(db_spec) {
            let tmp = NamedTempFile::new().map_err(|source| FuzzError::Io {
                path: std::path::PathBuf::from("<temp-sandbox>"),
                source,
            })?;
            let tmp_path = tmp.path().display().to_string();
            let mut twin_opts = TwinOptions::new(db_spec, tmp_path.clone());
            twin_opts.rows_per_table = Some(500);
            twin_opts.auto_mask = false;
            twin_opts.verify = false;
            twin_opts.timeout_secs = timeout_secs;
            create_twin(&twin_opts)?;
            return Self::load_sqlite(&tmp_path);
        }
        Self::load_sqlite(sqlite_path(db_spec))
    }

    fn load_sqlite(path: &str) -> Result<Self, FuzzError> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|error| FuzzError::db(format!("SQLite open failed for `{path}`: {error}")))?;

        let mut tbl_stmt = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
            )
            .map_err(|error| FuzzError::db(error.to_string()))?;
        let table_names: Vec<String> = tbl_stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|error| FuzzError::db(error.to_string()))?
            .filter_map(Result::ok)
            .collect();

        let mut tables = BTreeMap::new();
        for name in table_names {
            let mut info_stmt = conn
                .prepare(&format!("PRAGMA table_info({})", qid(&name)))
                .map_err(|error| FuzzError::db(error.to_string()))?;
            let columns: Vec<SandboxColumn> = info_stmt
                .query_map([], |row| {
                    let col_name: String = row.get(1)?;
                    let data_type: String = row.get(2)?;
                    let notnull: i64 = row.get(3)?;
                    let pk: i64 = row.get(5)?;
                    let upper = data_type.to_ascii_uppercase();
                    let is_numeric = upper.contains("INT")
                        || upper.contains("REAL")
                        || upper.contains("FLOA")
                        || upper.contains("DOUB")
                        || upper.contains("NUM")
                        || upper.contains("DEC");
                    Ok(SandboxColumn {
                        name: col_name,
                        data_type: if data_type.trim().is_empty() {
                            "TEXT".to_string()
                        } else {
                            data_type
                        },
                        is_numeric,
                        is_primary_key: pk > 0,
                        nullable: notnull == 0,
                    })
                })
                .map_err(|error| FuzzError::db(error.to_string()))?
                .filter_map(Result::ok)
                .collect();

            if columns.is_empty() {
                continue;
            }
            let col_list = columns
                .iter()
                .map(|col| qid(&col.name))
                .collect::<Vec<_>>()
                .join(", ");
            let mut sel = conn
                .prepare(&format!("SELECT {col_list} FROM {} LIMIT 2000", qid(&name)))
                .map_err(|error| FuzzError::db(error.to_string()))?;
            let mut rows = Vec::new();
            let mut raw_rows = sel
                .query([])
                .map_err(|error| FuzzError::db(error.to_string()))?;
            while let Some(row) = raw_rows
                .next()
                .map_err(|error| FuzzError::db(error.to_string()))?
            {
                let mut vals = Vec::with_capacity(columns.len());
                for idx in 0..columns.len() {
                    let cell = match row
                        .get_ref(idx)
                        .map_err(|error| FuzzError::db(error.to_string()))?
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
            tables.insert(
                name.clone(),
                SandboxTable {
                    name,
                    columns,
                    rows,
                },
            );
        }
        Ok(Self { tables })
    }

    pub fn open_fresh_memory(&self) -> Result<Connection, FuzzError> {
        let mut conn = Connection::open_in_memory()
            .map_err(|error| FuzzError::db(format!("SQLite memory sandbox error: {error}")))?;
        conn.execute_batch("PRAGMA foreign_keys = OFF;")
            .map_err(|error| FuzzError::db(error.to_string()))?;

        for table in self.tables.values() {
            let col_defs = table
                .columns
                .iter()
                .map(|col| format!("{} {}", qid(&col.name), col.data_type))
                .collect::<Vec<_>>()
                .join(", ");
            let ddl = format!("CREATE TABLE {} ({col_defs})", qid(&table.name));
            conn.execute(&ddl, [])
                .map_err(|error| FuzzError::db(error.to_string()))?;
        }

        let tx = conn
            .transaction()
            .map_err(|error| FuzzError::db(error.to_string()))?;
        for table in self.tables.values() {
            if table.rows.is_empty() {
                continue;
            }
            let col_list = table
                .columns
                .iter()
                .map(|col| qid(&col.name))
                .collect::<Vec<_>>()
                .join(", ");
            let placeholders = vec!["?"; table.columns.len()].join(", ");
            let insert_sql = format!(
                "INSERT INTO {} ({col_list}) VALUES ({placeholders})",
                qid(&table.name)
            );
            let mut stmt = tx
                .prepare(&insert_sql)
                .map_err(|error| FuzzError::db(error.to_string()))?;
            for row in &table.rows {
                stmt.execute(params_from_iter(row.iter()))
                    .map_err(|error| FuzzError::db(error.to_string()))?;
            }
        }
        tx.commit()
            .map_err(|error| FuzzError::db(error.to_string()))?;
        Ok(conn)
    }

    pub fn resolve_table_name(&self, needle: &str) -> Option<String> {
        if self.tables.contains_key(needle) {
            return Some(needle.to_string());
        }
        let lower = needle.to_ascii_lowercase();
        let bare = lower.rsplit_once('.').map_or(lower.as_str(), |(_, b)| b);
        self.tables
            .keys()
            .find(|name| {
                let n = name.to_ascii_lowercase();
                n == lower || n == bare || n.rsplit_once('.').is_some_and(|(_, b)| b == bare)
            })
            .cloned()
    }
}
