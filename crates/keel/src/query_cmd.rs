use crate::builtin::emit_payload;
use crate::cmdutil::{emit_error, resolve_input_path};
use crate::fuzz_cmd::resolve_db_url;
use keel_core::cli::OutputFormat;
use keel_graph::ProjectContext;
use keel_query::{
    QueryOptions, SourceBinding, export_result, render_table_human, render_table_md, run_query,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
struct QueryCliArgs {
    positionals: Vec<String>,
    values: HashMap<String, String>,
    sources: Vec<String>,
    flags: HashSet<String>,
}

pub fn query_command(args: &[OsString], format: OutputFormat) -> i32 {
    if args
        .first()
        .is_some_and(|first| matches!(first.to_string_lossy().as_ref(), "--help" | "-h"))
    {
        print_query_help();
        return keel_core::envelope::EXIT_OK;
    }

    let parsed = match parse_query_args(args) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    if parsed.flags.contains("help") {
        print_query_help();
        return keel_core::envelope::EXIT_OK;
    }

    let base = parsed
        .values
        .get("dir")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let context = ProjectContext::discover(&base).ok().flatten();

    let mut bindings: Vec<SourceBinding> = Vec::new();
    for raw in &parsed.sources {
        bindings.push(parse_source_binding(raw, &base, context.as_ref()));
    }

    let sql = if let Some(file_arg) = parsed.values.get("file") {
        let path = resolve_input_path(file_arg, &base);
        match std::fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) => {
                return emit_error(
                    format,
                    "E_IO",
                    &format!("failed reading {}: {error}", path.display()),
                );
            }
        }
    } else if let Some(inline) = parsed.values.get("sql") {
        inline.clone()
    } else {
        match parsed.positionals.as_slice() {
            [only] => only.clone(),
            [first, second, ..] => {
                bindings.insert(0, parse_source_binding(first, &base, context.as_ref()));
                second.clone()
            }
            [] => {
                return emit_error(
                    format,
                    "E_USAGE",
                    "usage: keel query [SOURCE] <SQL> [--source alias=path] [--file query.sql] [--out result.csv] [--limit N]",
                );
            }
        }
    };

    if bindings.is_empty() {
        let db_raw = parsed
            .values
            .get("db")
            .cloned()
            .or_else(|| parsed.values.get("dsn").cloned())
            .or_else(|| {
                std::env::var("DATABASE_URL")
                    .ok()
                    .filter(|val| !val.trim().is_empty())
            })
            .or_else(|| {
                context
                    .as_ref()
                    .and_then(|ctx| ctx.db_url().map(str::to_string))
            });
        if let Some(raw) = db_raw {
            bindings.push(SourceBinding {
                alias: None,
                spec: resolve_db_url(&raw, &base, context.as_ref()),
            });
        }
    }

    let max_rows = match parsed.values.get("limit") {
        Some(raw) => match raw.parse::<usize>() {
            Ok(n) => Some(n),
            Err(_) => return emit_error(format, "E_USAGE", "invalid integer for --limit"),
        },
        None => None,
    };
    let timeout_secs = match parsed.values.get("timeout-secs") {
        Some(raw) => match raw.parse::<u64>() {
            Ok(n) => n,
            Err(_) => return emit_error(format, "E_USAGE", "invalid integer for --timeout-secs"),
        },
        None => 30,
    };

    let mut opts = QueryOptions::new(sql);
    opts.sources = bindings;
    opts.max_rows = max_rows;
    opts.timeout_secs = timeout_secs;

    match run_query(&opts) {
        Ok(result) => {
            if let Some(out_raw) = parsed.values.get("out") {
                let out_path = resolve_input_path(out_raw, &base);
                if let Err(error) = export_result(&result, &out_path) {
                    return emit_error(format, error.code(), &error.to_string());
                }
            }
            let payload: Value =
                serde_json::to_value(&result).unwrap_or_else(|_| json!({"ok": result.ok}));
            let human = render_table_human(&result);
            let md = render_table_md(&result);
            emit_payload(&payload, format, &human, &md);
            keel_core::envelope::EXIT_OK
        }
        Err(error) => emit_error(format, error.code(), &error.to_string()),
    }
}

pub fn parse_source_binding(
    raw: &str,
    base: &Path,
    context: Option<&ProjectContext>,
) -> SourceBinding {
    if !raw.contains("://")
        && let Some((alias, spec)) = raw.split_once('=')
        && !alias.trim().is_empty()
        && !spec.trim().is_empty()
    {
        return SourceBinding {
            alias: Some(alias.trim().to_string()),
            spec: resolve_source_spec(spec.trim(), base, context),
        };
    }
    SourceBinding {
        alias: None,
        spec: resolve_source_spec(raw.trim(), base, context),
    }
}

pub fn resolve_source_spec(raw: &str, base: &Path, context: Option<&ProjectContext>) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.starts_with("postgres://")
        || lower.starts_with("postgresql://")
        || lower.starts_with("pg://")
        || lower.starts_with("sqlite://")
    {
        return resolve_db_url(raw, base, context);
    }
    if let Some((path_part, frag)) = raw.rsplit_once('#')
        && !frag.is_empty()
    {
        let resolved = resolve_input_path(path_part, base);
        return format!("{}#{frag}", resolved.display());
    }
    resolve_input_path(raw, base).display().to_string()
}

fn parse_query_args(args: &[OsString]) -> Result<QueryCliArgs, String> {
    let value_keys: HashSet<&str> = [
        "file",
        "sql",
        "db",
        "dsn",
        "out",
        "limit",
        "dir",
        "timeout-secs",
    ]
    .into_iter()
    .collect();
    let flag_keys: HashSet<&str> = ["help"].into_iter().collect();

    let mut parsed = QueryCliArgs::default();
    let mut index = 0usize;
    while index < args.len() {
        let text = args[index].to_string_lossy().to_string();
        if text == "-h" {
            parsed.flags.insert("help".to_string());
            index += 1;
            continue;
        }
        if text == "-o" {
            let Some(val) = args.get(index + 1) else {
                return Err("missing value for -o".to_string());
            };
            parsed
                .values
                .insert("out".to_string(), val.to_string_lossy().to_string());
            index += 2;
            continue;
        }
        if text == "-s" {
            let Some(val) = args.get(index + 1) else {
                return Err("missing value for -s".to_string());
            };
            parsed.sources.push(val.to_string_lossy().to_string());
            index += 2;
            continue;
        }
        if let Some(raw) = text.strip_prefix("--") {
            let (key, inline) = raw
                .split_once('=')
                .map_or((raw, None), |(k, v)| (k, Some(v.to_string())));
            if key == "source" {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        let Some(next) = args.get(index + 1) else {
                            return Err("missing value for --source".to_string());
                        };
                        index += 1;
                        next.to_string_lossy().to_string()
                    }
                };
                parsed.sources.push(value);
            } else if value_keys.contains(key) {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        let Some(next) = args.get(index + 1) else {
                            return Err(format!("missing value for --{key}"));
                        };
                        index += 1;
                        next.to_string_lossy().to_string()
                    }
                };
                parsed.values.insert(key.to_string(), value);
            } else if flag_keys.contains(key) {
                if inline.is_some() {
                    return Err(format!("--{key} does not accept a value"));
                }
                parsed.flags.insert(key.to_string());
            } else {
                return Err(format!("unknown option --{key}"));
            }
        } else {
            parsed.positionals.push(text);
        }
        index += 1;
    }
    Ok(parsed)
}

fn print_query_help() {
    println!(
        "keel query — Universal read-only SQL across CSV, TSV, JSONL, Parquet, Excel/ODS, SQLite, and PostgreSQL\n\n\
Usage:\n\
  keel query [SOURCE] <SQL> [options]\n\
  keel query --source a=file1.csv --source b=file2.parquet <SQL> [options]\n\n\
Options:\n\
  -s, --source <ALIAS=PATH>   Register a file, sheet (file.xlsx#Sheet), or DB source (repeatable)\n\
  --file <PATH.sql>           Read SQL query from a file\n\
  --db, --dsn <URL>           Database source (auto-hydrates from DATABASE_URL or .keel/keel.toml)\n\
  -o, --out <PATH>            Export query results to .csv, .tsv, .jsonl, or .json\n\
  --limit <N>                 Maximum rows to return\n\
  --dir <DIR>                 Project directory for .keel context discovery\n\
  --timeout-secs <N>          Database connection timeout in seconds (default: 30)"
    );
}
