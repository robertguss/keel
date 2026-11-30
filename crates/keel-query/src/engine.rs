use crate::error::QueryError;
use crate::loader::{load_sources_into_sqlite, qid};
use crate::model::{
    ColumnExploreStats, ExploreSnapshot, LoadedTableMeta, QueryOptions, QueryResult, SourceBinding,
    TableExploreSnapshot,
};
use rusqlite::{Connection, types::ValueRef};
use serde_json::{Map, Value};
use sqlparser::ast::Statement;
use sqlparser::dialect::{PostgreSqlDialect, SQLiteDialect};
use sqlparser::parser::Parser;
use std::collections::HashMap;
use std::time::Instant;

pub struct QuerySession {
    conn: Connection,
    tables: Vec<LoadedTableMeta>,
}

impl QuerySession {
    pub fn open(sources: &[SourceBinding], timeout_secs: u64) -> Result<Self, QueryError> {
        if sources.is_empty() {
            return Err(QueryError::config(
                "No data sources provided for query",
                "Pass a file/DB positional argument, `--source alias=path`, `--db URL`, or initialize `.keel`.",
            ));
        }
        let mut conn = Connection::open_in_memory()
            .map_err(|error| QueryError::db(format!("SQLite memory init failed: {error}")))?;
        let tables = load_sources_into_sqlite(&mut conn, sources, timeout_secs)?;
        Ok(Self { conn, tables })
    }

    pub fn tables(&self) -> &[LoadedTableMeta] {
        &self.tables
    }

    pub fn execute(&self, sql: &str, max_rows: Option<usize>) -> Result<QueryResult, QueryError> {
        let clean_sql = sql.trim().trim_end_matches(';').trim();
        validate_read_only_sql(clean_sql)?;

        let started = Instant::now();
        let mut stmt = self
            .conn
            .prepare(clean_sql)
            .map_err(|error| QueryError::db(error.to_string()))?;
        let columns: Vec<String> = stmt
            .column_names()
            .into_iter()
            .map(str::to_string)
            .collect();

        let mut rows = Vec::new();
        let mut truncated = false;
        let mut raw_rows = stmt
            .query([])
            .map_err(|error| QueryError::db(error.to_string()))?;

        while let Some(row) = raw_rows
            .next()
            .map_err(|error| QueryError::db(error.to_string()))?
        {
            if let Some(limit) = max_rows
                && rows.len() >= limit
            {
                truncated = true;
                break;
            }
            let mut map = Map::with_capacity(columns.len());
            for (idx, col_name) in columns.iter().enumerate() {
                let val = match row
                    .get_ref(idx)
                    .map_err(|error| QueryError::db(error.to_string()))?
                {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(v) => Value::from(v),
                    ValueRef::Real(v) => {
                        serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
                    }
                    ValueRef::Text(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
                    ValueRef::Blob(b) => Value::String(format!("<blob {} bytes>", b.len())),
                };
                map.insert(col_name.clone(), val);
            }
            rows.push(map);
        }

        Ok(QueryResult {
            ok: true,
            columns,
            row_count: rows.len(),
            truncated,
            elapsed_ms: started.elapsed().as_millis(),
            sources: self.tables.clone(),
            rows,
        })
    }

    pub fn explore_snapshot(&self, sample_limit: usize) -> Result<ExploreSnapshot, QueryError> {
        let mut snapshots = Vec::with_capacity(self.tables.len());
        for meta in &self.tables {
            let mut info_stmt = self
                .conn
                .prepare(&format!("PRAGMA table_info({})", qid(&meta.table)))
                .map_err(|error| QueryError::db(error.to_string()))?;
            let col_defs: Vec<(String, String)> = info_stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(1)?, row.get::<_, String>(2)?))
                })
                .map_err(|error| QueryError::db(error.to_string()))?
                .filter_map(Result::ok)
                .collect();

            let mut columns = Vec::with_capacity(col_defs.len());
            for (col_name, data_type) in &col_defs {
                let mut sel = self
                    .conn
                    .prepare(&format!(
                        "SELECT {} FROM {}",
                        qid(col_name),
                        qid(&meta.table)
                    ))
                    .map_err(|error| QueryError::db(error.to_string()))?;
                let mut raw_rows = sel
                    .query([])
                    .map_err(|error| QueryError::db(error.to_string()))?;
                let mut null_count = 0usize;
                let mut freq: HashMap<String, usize> = HashMap::new();
                let mut min_num: Option<f64> = None;
                let mut max_num: Option<f64> = None;
                let mut min_str: Option<String> = None;
                let mut max_str: Option<String> = None;
                let is_numeric = {
                    let upper = data_type.to_ascii_uppercase();
                    upper.contains("INT")
                        || upper.contains("REAL")
                        || upper.contains("NUM")
                        || upper.contains("FLOA")
                        || upper.contains("DOUB")
                };

                while let Some(row) = raw_rows
                    .next()
                    .map_err(|error| QueryError::db(error.to_string()))?
                {
                    let display = match row
                        .get_ref(0)
                        .map_err(|error| QueryError::db(error.to_string()))?
                    {
                        ValueRef::Null => {
                            null_count += 1;
                            continue;
                        }
                        ValueRef::Integer(v) => {
                            let f = v as f64;
                            min_num = Some(min_num.map_or(f, |m| m.min(f)));
                            max_num = Some(max_num.map_or(f, |m| m.max(f)));
                            v.to_string()
                        }
                        ValueRef::Real(v) => {
                            if v.is_finite() {
                                min_num = Some(min_num.map_or(v, |m| m.min(v)));
                                max_num = Some(max_num.map_or(v, |m| m.max(v)));
                            }
                            format!("{v}")
                        }
                        ValueRef::Text(b) => {
                            let s = String::from_utf8_lossy(b).into_owned();
                            if min_str.as_ref().is_none_or(|m| s < *m) {
                                min_str = Some(s.clone());
                            }
                            if max_str.as_ref().is_none_or(|m| s > *m) {
                                max_str = Some(s.clone());
                            }
                            s
                        }
                        ValueRef::Blob(b) => format!("<blob {} bytes>", b.len()),
                    };
                    *freq.entry(display).or_insert(0) += 1;
                }

                let distinct_count = freq.len();
                let mut top: Vec<(String, usize)> = freq.into_iter().collect();
                top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                top.truncate(5);

                let (min_value, max_value) = if is_numeric && min_num.is_some() {
                    (min_num.map(format_num), max_num.map(format_num))
                } else {
                    (min_str, max_str)
                };

                columns.push(ColumnExploreStats {
                    name: col_name.clone(),
                    data_type: data_type.clone(),
                    null_count,
                    distinct_count,
                    min_value,
                    max_value,
                    top_values: top,
                });
            }

            let sample_sql = format!(
                "SELECT * FROM {} LIMIT {}",
                qid(&meta.table),
                sample_limit.max(1)
            );
            let sample = self.execute(&sample_sql, Some(sample_limit.max(1)))?;
            snapshots.push(TableExploreSnapshot {
                table: meta.table.clone(),
                source: meta.source.clone(),
                row_count: meta.row_count,
                columns,
                sample_rows: sample.rows,
            });
        }
        Ok(ExploreSnapshot {
            ok: true,
            tables: snapshots,
        })
    }
}

pub fn run_query(opts: &QueryOptions) -> Result<QueryResult, QueryError> {
    let session = QuerySession::open(&opts.sources, opts.timeout_secs)?;
    session.execute(&opts.sql, opts.max_rows)
}

fn validate_read_only_sql(sql: &str) -> Result<(), QueryError> {
    if sql.is_empty() {
        return Err(QueryError::config(
            "SQL query is empty",
            "Provide a read-only SELECT or WITH query.",
        ));
    }
    let sqlite = SQLiteDialect {};
    let postgres = PostgreSqlDialect {};
    let statements = Parser::parse_sql(&sqlite, sql)
        .or_else(|_| Parser::parse_sql(&postgres, sql))
        .map_err(|error| QueryError::Parse {
            detail: error.to_string(),
        })?;
    if statements.len() != 1 {
        return Err(QueryError::config(
            "keel query expects a single read-only SQL statement",
            "Pass one SELECT, WITH, or EXPLAIN statement.",
        ));
    }
    match &statements[0] {
        Statement::Query(_) | Statement::Explain { .. } => Ok(()),
        _ => Err(QueryError::config(
            "keel query is strictly read-only and refuses DDL/DML statements",
            "Use SELECT or WITH queries.",
        )),
    }
}

fn format_num(val: f64) -> String {
    if val.fract() == 0.0 && val.abs() < 9e15 {
        format!("{}", val as i64)
    } else {
        format!("{val:.4}")
    }
}

pub fn render_table_human(result: &QueryResult) -> String {
    if result.columns.is_empty() {
        return format!("0 rows ({} ms)\n", result.elapsed_ms);
    }
    let mut widths: Vec<usize> = result.columns.iter().map(|c| c.chars().count()).collect();
    let formatted_rows: Vec<Vec<String>> = result
        .rows
        .iter()
        .map(|row| {
            result
                .columns
                .iter()
                .enumerate()
                .map(|(idx, col)| {
                    let cell = value_to_display(row.get(col));
                    let len = cell.chars().count().min(48);
                    if len > widths[idx] {
                        widths[idx] = len;
                    }
                    if cell.chars().count() > 48 {
                        let clipped: String = cell.chars().take(47).collect();
                        format!("{clipped}…")
                    } else {
                        cell
                    }
                })
                .collect()
        })
        .collect();

    let mut out = String::new();
    let header_line: Vec<String> = result
        .columns
        .iter()
        .enumerate()
        .map(|(idx, col)| format!("{:<width$}", col, width = widths[idx]))
        .collect();
    out.push_str(&header_line.join(" | "));
    out.push('\n');
    let sep_line: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
    out.push_str(&sep_line.join("-+-"));
    out.push('\n');
    for row in formatted_rows {
        let cells: Vec<String> = row
            .iter()
            .enumerate()
            .map(|(idx, val)| format!("{:<width$}", val, width = widths[idx]))
            .collect();
        out.push_str(&cells.join(" | "));
        out.push('\n');
    }
    let trunc = if result.truncated { " (truncated)" } else { "" };
    out.push_str(&format!(
        "({} row(s){trunc}, {} ms)\n",
        result.row_count, result.elapsed_ms
    ));
    out
}

pub fn render_table_md(result: &QueryResult) -> String {
    if result.columns.is_empty() {
        return "_0 rows_\n".to_string();
    }
    let mut out = String::new();
    out.push_str("| ");
    out.push_str(&result.columns.join(" | "));
    out.push_str(" |\n| ");
    out.push_str(
        &result
            .columns
            .iter()
            .map(|_| "---")
            .collect::<Vec<_>>()
            .join(" | "),
    );
    out.push_str(" |\n");
    for row in &result.rows {
        let cells: Vec<String> = result
            .columns
            .iter()
            .map(|col| value_to_display(row.get(col)).replace('|', "\\|"))
            .collect();
        out.push_str("| ");
        out.push_str(&cells.join(" | "));
        out.push_str(" |\n");
    }
    out
}

pub fn value_to_display(val: Option<&Value>) -> String {
    match val {
        None | Some(Value::Null) => "NULL".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(other) => other.to_string(),
    }
}
