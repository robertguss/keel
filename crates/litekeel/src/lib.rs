pub mod error;
pub mod ingest;
pub mod ops;
pub mod output;
pub mod skill;

use crate::error::{LitekeelError, Result};
use crate::ingest::{InsertOptions, WriteMode, ingest_into_sqlite};
use crate::ops::{
    TransformOptions, analyze_tables, create_index, enable_fts, extract_columns, get_schema,
    list_tables, optimize_db, run_query, search_fts, transform_table,
};
use crate::output::{
    OutputFormat, ResolvedFormat, print_analysis, print_error, print_extract, print_fts,
    print_insert, print_optimize, print_query, print_tables, print_transform,
};
use clap::{Parser, Subcommand};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "litekeel",
    version,
    about = "Blazing-fast, single-binary Rust drop-in for sqlite-utils (DX + AX)."
)]
pub struct Cli {
    /// Output format: auto, human, agent, json, jsonl, csv, or tsv.
    #[arg(long, global = true, value_enum, default_value_t = OutputFormat::Auto)]
    format: OutputFormat,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Insert CSV, TSV, JSON, JSONL, or Parquet records into a SQLite table (auto-creates table).
    Insert {
        /// Path to SQLite database (created if missing).
        db: String,
        /// Target table name.
        table: String,
        /// Input file path (`.csv`, `.tsv`, `.json`, `.jsonl`, `.parquet`) or `-` for stdin.
        file: String,
        /// Comma-separated primary key column(s).
        #[arg(long)]
        pk: Option<String>,
        /// Use INSERT OR REPLACE on conflict.
        #[arg(long)]
        replace: bool,
        /// Use INSERT OR IGNORE on conflict.
        #[arg(long)]
        ignore: bool,
        /// Automatically ALTER TABLE ADD COLUMN when new columns appear in input.
        #[arg(long)]
        alter: bool,
        /// Flatten nested JSON objects into `parent_child` columns.
        #[arg(long)]
        flatten: bool,
        /// Override input format (`csv`, `tsv`, `json`, `jsonl`, `parquet`).
        #[arg(long)]
        input_format: Option<String>,
        /// Rows per SQLite transaction batch (default 5000).
        #[arg(long, default_value_t = 5000)]
        batch_size: usize,
    },

    /// Upsert records into a SQLite table using ON CONFLICT(...) DO UPDATE SET.
    Upsert {
        /// Path to SQLite database.
        db: String,
        /// Target table name.
        table: String,
        /// Input file path or `-` for stdin.
        file: String,
        /// Comma-separated primary key column(s) required for ON CONFLICT.
        #[arg(long)]
        pk: String,
        /// Automatically ALTER TABLE ADD COLUMN when new columns appear in input.
        #[arg(long)]
        alter: bool,
        /// Flatten nested JSON objects into `parent_child` columns.
        #[arg(long)]
        flatten: bool,
        /// Override input format (`csv`, `tsv`, `json`, `jsonl`, `parquet`).
        #[arg(long)]
        input_format: Option<String>,
        /// Rows per transaction batch (default 5000).
        #[arg(long, default_value_t = 5000)]
        batch_size: usize,
    },

    /// Run a read-only SQL query and emit json, jsonl, csv, tsv, agent, or human output.
    Query {
        /// Path to SQLite database.
        db: String,
        /// SQL SELECT / WITH query.
        sql: String,
    },

    /// List tables (and optional views) with row counts, PKs, index counts, and FTS5 status.
    Tables {
        /// Path to SQLite database.
        db: String,
        /// Include SQL views as well.
        #[arg(long)]
        views: bool,
    },

    /// Print CREATE TABLE / INDEX / TRIGGER SQL DDL for a database or specific table.
    Schema {
        /// Path to SQLite database.
        db: String,
        /// Optional table name filter.
        table: Option<String>,
    },

    /// Create a B-tree or UNIQUE index on one or more columns.
    CreateIndex {
        /// Path to SQLite database.
        db: String,
        /// Target table name.
        table: String,
        /// Column(s) to index.
        #[arg(required = true)]
        columns: Vec<String>,
        /// Create a UNIQUE index.
        #[arg(long)]
        unique: bool,
        /// Add IF NOT EXISTS.
        #[arg(long)]
        if_not_exists: bool,
        /// Optional custom index name.
        #[arg(long)]
        name: Option<String>,
    },

    /// Enable SQLite FTS5 full-text search (`<table>_fts`) with optional auto-sync triggers.
    EnableFts {
        /// Path to SQLite database.
        db: String,
        /// Target table name.
        table: String,
        /// Text column(s) to index in FTS5.
        #[arg(required = true)]
        columns: Vec<String>,
        /// FTS5 tokenizer (e.g. `unicode61`, `porter`, `ascii`).
        #[arg(long, default_value = "unicode61")]
        tokenize: String,
        /// Install AFTER INSERT/UPDATE/DELETE triggers to keep FTS5 synchronized automatically.
        #[arg(long)]
        create_triggers: bool,
        /// Drop and rebuild an existing FTS5 index if present.
        #[arg(long)]
        replace: bool,
    },

    /// Run BM25-ranked FTS5 full-text search against a table indexed with `enable-fts`.
    Search {
        /// Path to SQLite database.
        db: String,
        /// Table name (searches `<table>_fts` joined back to `<table>`).
        table: String,
        /// FTS5 MATCH query string.
        query: String,
        /// Maximum rows to return (default 20).
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },

    /// Normalize repeated columns out into a separate lookup table + foreign key atomically.
    Extract {
        /// Path to SQLite database.
        db: String,
        /// Source table name.
        table: String,
        /// Column(s) to extract into the lookup table.
        #[arg(required = true)]
        columns: Vec<String>,
        /// Name of the new lookup table (e.g. `departments`).
        #[arg(long = "table")]
        lookup_table: String,
        /// Optional FK column name on the source table (defaults to `<lookup_table>_id`).
        #[arg(long)]
        fk_column: Option<String>,
    },

    /// Atomically rebuild a SQLite table to rename, drop, retype, set NOT NULL, or change PKs.
    Transform {
        /// Path to SQLite database.
        db: String,
        /// Target table name.
        table: String,
        /// Rename column (`old:new`), repeatable.
        #[arg(long)]
        rename: Vec<String>,
        /// Drop column, repeatable.
        #[arg(long)]
        drop: Vec<String>,
        /// Change column type (`col:INTEGER|REAL|TEXT`), repeatable.
        #[arg(long = "type")]
        col_type: Vec<String>,
        /// Mark column NOT NULL, repeatable.
        #[arg(long)]
        not_null: Vec<String>,
        /// Override primary key column(s) (comma-separated).
        #[arg(long)]
        pk: Option<String>,
    },

    /// Analyze tables & columns (null counts, distinct counts, min/max, top-5 most common values).
    Analyze {
        /// Path to SQLite database.
        db: String,
        /// Optional table name filter.
        table: Option<String>,
    },

    /// Optimize all FTS5 indexes, run ANALYZE, and VACUUM the database.
    Optimize {
        /// Path to SQLite database.
        db: String,
    },

    /// Print or install the bundled SKILL.md manual for AI coding & data agents.
    Skill {
        /// Install SKILL.md into `<dir>/litekeel/SKILL.md`.
        #[arg(long)]
        install: Option<PathBuf>,
    },
}
fn split_csv(opt: Option<String>) -> Vec<String> {
    opt.unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_kv_pairs(items: &[String], flag: &str) -> Result<HashMap<String, String>> {
    let mut map = HashMap::new();
    for item in items {
        let Some((k, v)) = item.split_once(':') else {
            return Err(LitekeelError::config(
                format!("Invalid `{flag}` argument `{item}` (expected `key:value`)"),
                format!("Pass `{flag} old_col:new_col`."),
            ));
        };
        map.insert(k.trim().to_string(), v.trim().to_string());
    }
    Ok(map)
}

fn run(cmd: Commands, fmt: ResolvedFormat) -> Result<i32> {
    match cmd {
        Commands::Insert {
            db,
            table,
            file,
            pk,
            replace,
            ignore,
            alter,
            flatten,
            input_format,
            batch_size,
        } => {
            let mode = if replace {
                WriteMode::Replace
            } else if ignore {
                WriteMode::Ignore
            } else {
                WriteMode::Insert
            };
            let opts = InsertOptions {
                pk: split_csv(pk),
                mode,
                alter,
                flatten,
                input_format,
                batch_size,
            };
            let report = ingest_into_sqlite(&db, &table, &file, &opts)?;
            print_insert(&report, fmt);
            Ok(0)
        }

        Commands::Upsert {
            db,
            table,
            file,
            pk,
            alter,
            flatten,
            input_format,
            batch_size,
        } => {
            let opts = InsertOptions {
                pk: split_csv(Some(pk)),
                mode: WriteMode::Upsert,
                alter,
                flatten,
                input_format,
                batch_size,
            };
            let report = ingest_into_sqlite(&db, &table, &file, &opts)?;
            print_insert(&report, fmt);
            Ok(0)
        }

        Commands::Query { db, sql } => {
            let res = run_query(&db, &sql)?;
            print_query(&res, fmt);
            Ok(0)
        }

        Commands::Tables { db, views } => {
            let res = list_tables(&db, views)?;
            print_tables(&res, fmt);
            Ok(0)
        }

        Commands::Schema { db, table } => {
            let ddls = get_schema(&db, table.as_deref())?;
            match fmt {
                ResolvedFormat::Json => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&ddls).unwrap_or_default()
                    );
                }
                _ => {
                    for ddl in ddls {
                        println!("{ddl};\n");
                    }
                }
            }
            Ok(0)
        }

        Commands::CreateIndex {
            db,
            table,
            columns,
            unique,
            if_not_exists,
            name,
        } => {
            let idx_name = create_index(
                &db,
                &table,
                &columns,
                unique,
                if_not_exists,
                name.as_deref(),
            )?;
            match fmt {
                ResolvedFormat::Json | ResolvedFormat::Jsonl => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "ok": true,
                            "index": idx_name,
                            "table": table,
                            "columns": columns,
                            "unique": unique
                        }))
                        .unwrap_or_default()
                    );
                }
                ResolvedFormat::Agent => {
                    println!(
                        "{}",
                        serde_json::to_string(&serde_json::json!({
                            "ok": true,
                            "index": idx_name,
                            "table": table,
                            "columns": columns,
                            "unique": unique
                        }))
                        .unwrap_or_default()
                    );
                }
                ResolvedFormat::Md => {
                    println!(
                        "status: OK | index: {} | table: {} | columns: [{}] | unique: {}",
                        idx_name,
                        table,
                        columns.join(", "),
                        unique
                    );
                }
                _ => {
                    println!(
                        "Created {}index `{idx_name}` on `{table}` ({})",
                        if unique { "UNIQUE " } else { "" },
                        columns.join(", ")
                    );
                }
            }
            Ok(0)
        }

        Commands::EnableFts {
            db,
            table,
            columns,
            tokenize,
            create_triggers,
            replace,
        } => {
            let report = enable_fts(&db, &table, &columns, &tokenize, create_triggers, replace)?;
            print_fts(&report, fmt);
            Ok(0)
        }

        Commands::Search {
            db,
            table,
            query,
            limit,
        } => {
            let res = search_fts(&db, &table, &query, limit)?;
            print_query(&res, fmt);
            Ok(0)
        }

        Commands::Extract {
            db,
            table,
            columns,
            lookup_table,
            fk_column,
        } => {
            let report =
                extract_columns(&db, &table, &columns, &lookup_table, fk_column.as_deref())?;
            print_extract(&report, fmt);
            Ok(0)
        }

        Commands::Transform {
            db,
            table,
            rename,
            drop,
            col_type,
            not_null,
            pk,
        } => {
            let opts = TransformOptions {
                renames: parse_kv_pairs(&rename, "--rename")?,
                drops: drop.into_iter().collect::<HashSet<_>>(),
                types: parse_kv_pairs(&col_type, "--type")?,
                not_nulls: not_null.into_iter().collect::<HashSet<_>>(),
                pk: pk.map(|p| split_csv(Some(p))),
            };
            let report = transform_table(&db, &table, &opts)?;
            print_transform(&report, fmt);
            Ok(0)
        }

        Commands::Analyze { db, table } => {
            let cols = analyze_tables(&db, table.as_deref())?;
            print_analysis(&cols, fmt);
            Ok(0)
        }

        Commands::Optimize { db } => {
            let report = optimize_db(&db)?;
            print_optimize(&report, fmt);
            Ok(0)
        }

        Commands::Skill { install } => {
            if let Some(dir) = install {
                let path = skill::install_skill(&dir)?;
                match fmt {
                    ResolvedFormat::Json => {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "ok": true,
                                "installed": path
                            }))
                            .unwrap_or_default()
                        );
                    }
                    _ => println!("Installed litekeel SKILL.md -> {path}"),
                }
            } else {
                print!("{}", skill::SKILL_MD);
            }
            Ok(0)
        }
    }
}

pub fn clap_command() -> clap::Command {
    <Cli as clap::CommandFactory>::command()
}

pub fn run_from_args<I, T>(args: I) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(err) => {
            let code = match err.kind() {
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion => 0,
                _ => 2,
            };
            let _print_result = err.print();
            return code;
        }
    };
    let fmt = cli.format.resolve();

    match run(cli.command, fmt) {
        Ok(code) => code,
        Err(err) => {
            print_error(&err, fmt);
            2
        }
    }
}
