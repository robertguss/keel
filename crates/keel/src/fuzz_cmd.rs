use crate::builtin::emit_payload;
use crate::cmdutil::{emit_error, resolve_input_path};
use keel_core::cli::OutputFormat;
use keel_fuzz::{FuzzOptions, MutationKind, fuzz_query};
use keel_graph::ProjectContext;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
struct FuzzCliArgs {
    positionals: Vec<String>,
    values: HashMap<String, String>,
    assertions: Vec<String>,
    mutations: Vec<String>,
    flags: HashSet<String>,
}

pub fn fuzz_command(args: &[OsString], format: OutputFormat) -> i32 {
    if args
        .first()
        .is_some_and(|first| matches!(first.to_string_lossy().as_ref(), "--help" | "-h"))
    {
        print_fuzz_help();
        return keel_core::envelope::EXIT_OK;
    }

    let parsed = match parse_fuzz_args(args) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    if parsed.flags.contains("help") {
        print_fuzz_help();
        return keel_core::envelope::EXIT_OK;
    }

    let base = parsed
        .values
        .get("dir")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));

    let (sql, query_label, discovery_root) = match load_sql_input(&parsed, &base) {
        Ok(loaded) => loaded,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };

    let context = ProjectContext::discover(&discovery_root)
        .ok()
        .flatten()
        .or_else(|| ProjectContext::discover(&base).ok().flatten());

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
    let Some(db_raw) = db_raw else {
        return emit_error(
            format,
            "E_MISSING_DB",
            "keel fuzz requires --db, DATABASE_URL, or an initialized .keel project",
        );
    };
    let db = resolve_db_url(&db_raw, &base, context.as_ref());

    let mutations = if parsed.mutations.is_empty() {
        MutationKind::all()
    } else {
        let mut out = Vec::new();
        for raw in &parsed.mutations {
            match MutationKind::parse(raw) {
                Some(kind) => out.push(kind),
                None => {
                    return emit_error(
                        format,
                        "E_USAGE",
                        &format!(
                            "unknown --mutations value `{raw}` (use: null_injection, duplicate_join_key, empty_table, zero_and_negative_values, case_and_whitespace_drift, all_null_column)"
                        ),
                    );
                }
            }
        }
        out
    };

    let timeout_secs = match parsed.values.get("timeout-secs") {
        Some(raw) => match raw.parse::<u64>() {
            Ok(secs) => secs,
            Err(_) => {
                return emit_error(
                    format,
                    "E_USAGE",
                    "invalid integer value for --timeout-secs",
                );
            }
        },
        None => 30,
    };

    let receipt_html = parsed
        .values
        .get("receipt")
        .or_else(|| parsed.values.get("html"))
        .map(|raw| resolve_input_path(raw, &base));

    let mut opts = FuzzOptions::new(db, sql);
    opts.query_label = query_label;
    opts.mutations = mutations;
    opts.assertions = parsed.assertions;
    opts.strict = parsed.flags.contains("strict");
    opts.graph = context.as_ref().and_then(|ctx| ctx.graph.clone());
    opts.receipt_html = receipt_html;
    opts.timeout_secs = timeout_secs;

    match fuzz_query(&opts) {
        Ok(report) => {
            let payload: Value =
                serde_json::to_value(&report).unwrap_or_else(|_| json!({"ok": report.ok}));
            let human = format!(
                "keel fuzz: {} | scenarios={} baseline_rows={} high={} medium={} info={}\n",
                report.verdict,
                report.scenarios_run,
                report.baseline.row_count,
                report.high_count,
                report.medium_count,
                report.info_count
            );
            emit_payload(&payload, format, &human, &human);
            if report.ok {
                keel_core::envelope::EXIT_OK
            } else {
                keel_core::envelope::EXIT_CHECK_FAILED
            }
        }
        Err(error) => emit_error(format, error.code(), &error.to_string()),
    }
}

fn load_sql_input(parsed: &FuzzCliArgs, base: &Path) -> Result<(String, String, PathBuf), String> {
    if let Some(inline) = parsed
        .values
        .get("query")
        .or_else(|| parsed.values.get("sql"))
    {
        return Ok((inline.clone(), "<inline>".to_string(), base.to_path_buf()));
    }
    let Some(file_arg) = parsed.positionals.first() else {
        return Err(
            "usage: keel fuzz <FILE.sql | - | --query SQL> [--db URL] [--mutations CSV] [--assert EXPR] [--strict] [--receipt FILE.keel.html]"
                .to_string(),
        );
    };
    if file_arg == "-" {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|error| format!("failed reading SQL from stdin: {error}"))?;
        return Ok((buf, "<stdin>".to_string(), base.to_path_buf()));
    }
    let path = resolve_input_path(file_arg, base);
    let content = std::fs::read_to_string(&path)
        .map_err(|error| format!("failed reading {}: {error}", path.display()))?;
    let parent = path.parent().unwrap_or(base).to_path_buf();
    Ok((content, file_arg.clone(), parent))
}

pub fn resolve_db_url(raw: &str, base: &Path, context: Option<&ProjectContext>) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.starts_with("postgres://")
        || lower.starts_with("postgresql://")
        || lower.starts_with("pg://")
    {
        return raw.to_string();
    }
    if let Some(rest) = raw.strip_prefix("sqlite://") {
        let path = Path::new(rest);
        if path.is_absolute() {
            return raw.to_string();
        }
        let from_base = base.join(path);
        if from_base.exists() {
            return format!("sqlite://{}", from_base.display());
        }
        if let Some(ctx) = context {
            let from_root = ctx.root.join(path);
            if from_root.exists() {
                return format!("sqlite://{}", from_root.display());
            }
        }
        return format!("sqlite://{}", from_base.display());
    }
    resolve_input_path(raw, base).display().to_string()
}

fn parse_fuzz_args(args: &[OsString]) -> Result<FuzzCliArgs, String> {
    let value_keys: HashSet<&str> = [
        "db",
        "dsn",
        "query",
        "sql",
        "receipt",
        "html",
        "dir",
        "timeout-secs",
    ]
    .into_iter()
    .collect();
    let flag_keys: HashSet<&str> = ["strict", "help"].into_iter().collect();

    let mut parsed = FuzzCliArgs::default();
    let mut index = 0usize;
    while index < args.len() {
        let text = args[index].to_string_lossy().to_string();
        if text == "-h" {
            parsed.flags.insert("help".to_string());
            index += 1;
            continue;
        }
        if let Some(raw) = text.strip_prefix("--") {
            let (key, inline) = raw
                .split_once('=')
                .map_or((raw, None), |(k, v)| (k, Some(v.to_string())));
            if key == "assert" {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        let Some(next) = args.get(index + 1) else {
                            return Err("missing value for --assert".to_string());
                        };
                        index += 1;
                        next.to_string_lossy().to_string()
                    }
                };
                parsed.assertions.push(value);
            } else if key == "mutations" {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        let Some(next) = args.get(index + 1) else {
                            return Err("missing value for --mutations".to_string());
                        };
                        index += 1;
                        next.to_string_lossy().to_string()
                    }
                };
                parsed.mutations.extend(
                    value
                        .split(',')
                        .map(str::trim)
                        .filter(|part| !part.is_empty())
                        .map(str::to_string),
                );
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

fn print_fuzz_help() {
    println!(
        "keel fuzz — Adversarially fuzz SQL queries in an isolated sandbox for edge-case bugs\n\n\
Usage:\n\
  keel fuzz <FILE.sql | - | --query SQL> [options]\n\n\
Options:\n\
  --db, --dsn <URL>       Database URL (auto-hydrates from DATABASE_URL or .keel/keel.toml)\n\
  --query, --sql <SQL>    Inline SQL query to fuzz\n\
  --mutations <CSV>       Comma-separated mutations (null_injection, duplicate_join_key, empty_table, zero_and_negative_values, case_and_whitespace_drift, all_null_column)\n\
  --assert <EXPR>         SQL boolean assertion evaluated on every mutated sandbox (repeatable)\n\
  --strict                Fail on medium warnings as well as high findings\n\
  --receipt, --html <P>   Write self-contained offline .keel.html fuzz receipt\n\
  --dir <DIR>             Project directory for .keel context discovery\n\
  --timeout-secs <N>      Database connection timeout in seconds (default: 30)"
    );
}
