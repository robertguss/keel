use crate::error::LitekeelError;
use crate::ingest::InsertReport;
use crate::ops::{
    ColumnAnalysis, ExtractReport, FtsReport, OptimizeReport, QueryResult, TableSummary,
    TransformReport,
};
use clap::ValueEnum;
use owo_colors::OwoColorize;
use std::io::IsTerminal;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Auto,
    Human,
    Agent,
    Json,
    Md,
    Jsonl,
    Csv,
    Tsv,
}

impl OutputFormat {
    pub fn resolve(self) -> ResolvedFormat {
        match self {
            Self::Auto => {
                if std::io::stdout().is_terminal() {
                    ResolvedFormat::Human
                } else {
                    ResolvedFormat::Agent
                }
            }
            Self::Human => ResolvedFormat::Human,
            Self::Agent => ResolvedFormat::Agent,
            Self::Json => ResolvedFormat::Json,
            Self::Md => ResolvedFormat::Md,
            Self::Jsonl => ResolvedFormat::Jsonl,
            Self::Csv => ResolvedFormat::Csv,
            Self::Tsv => ResolvedFormat::Tsv,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedFormat {
    Human,
    Agent,
    Json,
    Md,
    Jsonl,
    Csv,
    Tsv,
}

pub fn print_error(err: &LitekeelError, fmt: ResolvedFormat) {
    match fmt {
        ResolvedFormat::Json | ResolvedFormat::Jsonl => {
            println!(
                "{}",
                serde_json::to_string_pretty(&err.to_envelope())
                    .unwrap_or_else(|_| "{}".to_string())
            );
        }
        ResolvedFormat::Agent => {
            let env = err.to_envelope();
            eprintln!(
                "{}",
                serde_json::to_string(&env).unwrap_or_else(|_| "{}".to_string())
            );
        }
        ResolvedFormat::Md => {
            let env = err.to_envelope();
            println!("status: ERROR");
            println!("code: {}", env.code);
            println!("message: {}", env.message);
            println!("fix_hint: {}", env.fix_hint);
        }
        ResolvedFormat::Human | ResolvedFormat::Csv | ResolvedFormat::Tsv => {
            eprintln!("{} [{}] {}", "error:".red().bold(), err.code(), err);
            eprintln!("{} {}", "hint:".cyan().bold(), err.fix_hint());
        }
    }
}

pub fn print_insert(r: &InsertReport, fmt: ResolvedFormat) {
    match fmt {
        ResolvedFormat::Json | ResolvedFormat::Jsonl => {
            println!("{}", serde_json::to_string_pretty(r).unwrap_or_default());
        }
        ResolvedFormat::Agent => {
            println!(
                "{}",
                serde_json::to_string(r).unwrap_or_else(|_| "{}".to_string())
            );
        }
        ResolvedFormat::Md => {
            println!(
                "status: OK | mode: {} | table: {} | rows: {} | created: {} | added_cols: [{}] | elapsed_ms: {} | rows_per_sec: {}",
                r.mode,
                r.table,
                r.rows_processed,
                r.table_created,
                r.columns_added.join(", "),
                r.elapsed_ms,
                r.rows_per_sec
            );
        }
        _ => {
            println!(
                "{} {} → {} ({} rows, {}ms, {} rows/s)",
                "⚓ litekeel".cyan().bold(),
                r.mode.green().bold(),
                r.table.bold(),
                r.rows_processed,
                r.elapsed_ms,
                r.rows_per_sec
            );
            if !r.columns_added.is_empty() {
                println!("   Added columns: {}", r.columns_added.join(", ").yellow());
            }
        }
    }
}

pub fn print_tables(tables: &[TableSummary], fmt: ResolvedFormat) {
    match fmt {
        ResolvedFormat::Json => {
            println!(
                "{}",
                serde_json::to_string_pretty(tables).unwrap_or_default()
            );
        }
        ResolvedFormat::Jsonl => {
            for t in tables {
                println!("{}", serde_json::to_string(t).unwrap_or_default());
            }
        }
        ResolvedFormat::Agent => {
            println!(
                "{}",
                serde_json::to_string(tables).unwrap_or_else(|_| "{}".to_string())
            );
        }
        ResolvedFormat::Md => {
            println!("tables: {}", tables.len());
            for t in tables {
                println!(
                    "  - {} [{}] rows={} cols={} pk=[{}] indexes={} fts={}",
                    t.name,
                    t.kind,
                    t.row_count,
                    t.column_count,
                    t.primary_key.join(","),
                    t.index_count,
                    t.fts_enabled
                );
            }
        }
        _ => {
            println!(
                "{} ({} tables)",
                "⚓ litekeel tables".cyan().bold(),
                tables.len()
            );
            for t in tables {
                let fts = if t.fts_enabled {
                    " [FTS5]".green().to_string()
                } else {
                    String::new()
                };
                println!(
                    "  {:<26} {:<6} {:>9} rows  {:>3} cols  pk=[{}]{fts}",
                    t.name.bold(),
                    t.kind.dimmed(),
                    t.row_count,
                    t.column_count,
                    t.primary_key.join(",")
                );
            }
        }
    }
}

pub fn print_query(q: &QueryResult, fmt: ResolvedFormat) {
    match fmt {
        ResolvedFormat::Json => {
            let objs: Vec<serde_json::Map<String, serde_json::Value>> = q
                .rows
                .iter()
                .map(|r| {
                    q.columns
                        .iter()
                        .zip(r.iter())
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect()
                })
                .collect();
            println!(
                "{}",
                serde_json::to_string_pretty(&objs).unwrap_or_default()
            );
        }
        ResolvedFormat::Jsonl => {
            for r in &q.rows {
                let obj: serde_json::Map<String, serde_json::Value> = q
                    .columns
                    .iter()
                    .zip(r.iter())
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                println!("{}", serde_json::to_string(&obj).unwrap_or_default());
            }
        }
        ResolvedFormat::Csv | ResolvedFormat::Tsv => {
            let delim = if fmt == ResolvedFormat::Tsv {
                b'\t'
            } else {
                b','
            };
            let mut wtr = csv::WriterBuilder::new()
                .delimiter(delim)
                .from_writer(std::io::stdout());
            let _ = wtr.write_record(&q.columns);
            for r in &q.rows {
                let rec: Vec<String> = r.iter().map(val_to_str).collect();
                let _ = wtr.write_record(&rec);
            }
            let _ = wtr.flush();
        }
        ResolvedFormat::Agent => {
            println!(
                "{}",
                serde_json::to_string(q).unwrap_or_else(|_| "{}".to_string())
            );
        }
        ResolvedFormat::Md => {
            println!(
                "rows: {} | columns: [{}]",
                q.row_count,
                q.columns.join(", ")
            );
            for (i, r) in q.rows.iter().enumerate() {
                let vals: Vec<String> = r.iter().map(|v| v.to_string()).collect();
                println!("  row_{}: [{}]", i + 1, vals.join(", "));
            }
        }
        ResolvedFormat::Human => {
            println!("{}", q.columns.join(" | ").bold());
            for r in &q.rows {
                let vals: Vec<String> = r.iter().map(val_to_str).collect();
                println!("{}", vals.join(" | "));
            }
            eprintln!("({} rows)", q.row_count);
        }
    }
}

pub fn print_fts(r: &FtsReport, fmt: ResolvedFormat) {
    match fmt {
        ResolvedFormat::Json | ResolvedFormat::Jsonl => {
            println!("{}", serde_json::to_string_pretty(r).unwrap_or_default());
        }
        ResolvedFormat::Agent => {
            println!(
                "{}",
                serde_json::to_string(r).unwrap_or_else(|_| "{}".to_string())
            );
        }
        ResolvedFormat::Md => {
            println!(
                "status: OK | fts_table: {} | columns: [{}] | tokenizer: {} | triggers: {} | rows_indexed: {}",
                r.fts_table,
                r.columns.join(", "),
                r.tokenizer,
                r.triggers_created,
                r.rows_indexed
            );
        }
        _ => {
            println!(
                "{} enabled FTS5 `{}` on `{}` ({} rows indexed, tokenizer={}, triggers={})",
                "⚓ litekeel".cyan().bold(),
                r.fts_table.green().bold(),
                r.table.bold(),
                r.rows_indexed,
                r.tokenizer,
                r.triggers_created
            );
        }
    }
}

pub fn print_extract(r: &ExtractReport, fmt: ResolvedFormat) {
    match fmt {
        ResolvedFormat::Json | ResolvedFormat::Jsonl => {
            println!("{}", serde_json::to_string_pretty(r).unwrap_or_default());
        }
        ResolvedFormat::Agent => {
            println!(
                "{}",
                serde_json::to_string(r).unwrap_or_else(|_| "{}".to_string())
            );
        }
        ResolvedFormat::Md => {
            println!(
                "status: OK | source: {} | lookup: {} ({} distinct rows) | fk_column: {} | extracted: [{}]",
                r.source_table,
                r.lookup_table,
                r.distinct_lookup_rows,
                r.fk_column,
                r.extracted_columns.join(", ")
            );
        }
        _ => {
            println!(
                "{} extracted [{}] from `{}` → `{}` ({} distinct rows, FK `{}`)",
                "⚓ litekeel".cyan().bold(),
                r.extracted_columns.join(", ").yellow(),
                r.source_table.bold(),
                r.lookup_table.green().bold(),
                r.distinct_lookup_rows,
                r.fk_column.cyan()
            );
        }
    }
}

pub fn print_transform(r: &TransformReport, fmt: ResolvedFormat) {
    match fmt {
        ResolvedFormat::Json | ResolvedFormat::Jsonl => {
            println!("{}", serde_json::to_string_pretty(r).unwrap_or_default());
        }
        ResolvedFormat::Agent => {
            println!(
                "{}",
                serde_json::to_string(r).unwrap_or_else(|_| "{}".to_string())
            );
        }
        ResolvedFormat::Md => {
            println!(
                "status: OK | table: {} | rows_preserved: {} | columns: [{}]",
                r.table,
                r.rows_preserved,
                r.columns_after.join(", ")
            );
        }
        _ => {
            println!(
                "{} transformed `{}` ({} rows preserved, {} columns)",
                "⚓ litekeel".cyan().bold(),
                r.table.bold(),
                r.rows_preserved,
                r.columns_after.len()
            );
        }
    }
}

pub fn print_analysis(cols: &[ColumnAnalysis], fmt: ResolvedFormat) {
    match fmt {
        ResolvedFormat::Json => {
            println!("{}", serde_json::to_string_pretty(cols).unwrap_or_default());
        }
        ResolvedFormat::Jsonl => {
            for c in cols {
                println!("{}", serde_json::to_string(c).unwrap_or_default());
            }
        }
        ResolvedFormat::Agent => {
            println!(
                "{}",
                serde_json::to_string(cols).unwrap_or_else(|_| "{}".to_string())
            );
        }
        ResolvedFormat::Md => {
            println!("analyzed_columns: {}", cols.len());
            for c in cols {
                let top: Vec<String> = c
                    .most_common
                    .iter()
                    .take(3)
                    .map(|v| format!("{}({})", v.value, v.count))
                    .collect();
                println!(
                    "  - {}.{}: rows={} nulls={} distinct={} min={} max={} top=[{}]",
                    c.table,
                    c.column,
                    c.total_rows,
                    c.null_count,
                    c.distinct_count,
                    c.min_value.as_deref().unwrap_or("NULL"),
                    c.max_value.as_deref().unwrap_or("NULL"),
                    top.join(", ")
                );
            }
        }
        _ => {
            println!(
                "{} ({} columns)",
                "⚓ litekeel analyze".cyan().bold(),
                cols.len()
            );
            for c in cols {
                let top: Vec<String> = c
                    .most_common
                    .iter()
                    .take(3)
                    .map(|v| format!("{} ({})", v.value, v.count))
                    .collect();
                println!(
                    "  {:<28} rows={:<6} nulls={:<5} distinct={:<6} top: {}",
                    format!("{}.{}", c.table, c.column).bold(),
                    c.total_rows,
                    c.null_count,
                    c.distinct_count,
                    top.join(", ")
                );
            }
        }
    }
}

pub fn print_optimize(r: &OptimizeReport, fmt: ResolvedFormat) {
    match fmt {
        ResolvedFormat::Json | ResolvedFormat::Jsonl => {
            println!("{}", serde_json::to_string_pretty(r).unwrap_or_default());
        }
        ResolvedFormat::Agent => {
            println!(
                "{}",
                serde_json::to_string(r).unwrap_or_else(|_| "{}".to_string())
            );
        }
        ResolvedFormat::Md => {
            println!(
                "status: OK | database: {} | bytes_before: {} | bytes_after: {} | bytes_saved: {} | fts_optimized: {}",
                r.database, r.bytes_before, r.bytes_after, r.bytes_saved, r.fts_tables_optimized
            );
        }
        _ => {
            println!(
                "{} optimized `{}` ({}B → {}B, saved {}B, {} FTS5 index(es))",
                "⚓ litekeel".cyan().bold(),
                r.database.bold(),
                r.bytes_before,
                r.bytes_after,
                r.bytes_saved,
                r.fts_tables_optimized
            );
        }
    }
}

fn val_to_str(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "".to_string(),
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}
