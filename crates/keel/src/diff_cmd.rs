use crate::cmdutil::{
    consume_option, consume_positional, emit_error, engine_args, has_option, option_value,
    remaining_args, scan_args, working_dir,
};
use keel_core::cli::OutputFormat;
use keel_graph::ProjectContext;
use serde_json::Value;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub fn diff_command(args: &[OsString], format: OutputFormat) -> i32 {
    let scan = scan_args(args);
    let mut consumed = BTreeSet::new();
    consume_option(&scan, &mut consumed, &["dir"]);
    let base = working_dir(&scan);
    let explicit_baseline_query = option_value(&scan, &["baseline-query"]);
    let explicit_candidate_query = option_value(&scan, &["candidate-query"]);
    let positional = scan
        .positionals
        .iter()
        .map(|(_, value)| value.clone())
        .collect::<Vec<_>>();

    if explicit_baseline_query.is_some() && explicit_candidate_query.is_some() {
        let remaining = remaining_args(&scan, &consumed);
        return diff_queries(None, None, &base, remaining, format);
    }

    if positional.len() < 2 {
        return emit_error(
            format,
            "E_USAGE",
            "usage: keel diff <A> <B> [engine flags...] or keel diff --baseline-query <SQL|FILE> --candidate-query <SQL|FILE>",
        );
    }
    let left = positional[0].clone();
    let right = positional[1].clone();
    consume_positional(&scan, &mut consumed, 0);
    consume_positional(&scan, &mut consumed, 1);
    let remaining = remaining_args(&scan, &consumed);

    if left.ends_with(".sql") && right.ends_with(".sql") {
        return diff_queries(Some(left), Some(right), &base, remaining, format);
    }
    if is_spreadsheet(&left) && is_spreadsheet(&right) {
        return sheetkeel::run_from_args(engine_args(
            "sheetkeel",
            format,
            "diff",
            &[left, right],
            &remaining,
        ));
    }
    if is_schema_source(&left, &base) && is_schema_source(&right, &base) {
        return mapkeel::run_from_args(engine_args(
            "mapkeel",
            format,
            "diff",
            &[left, right],
            &remaining,
        ));
    }
    if is_contract(&left, &base) && is_contract(&right, &base) {
        return datakeel::run_from_args(engine_args(
            "datakeel",
            format,
            "diff",
            &[left, right],
            &remaining,
        ));
    }
    if is_drift_baseline(&left, &base) {
        return driftkeel::run_from_args(engine_args(
            "driftkeel",
            format,
            "check",
            &[left, right],
            &remaining,
        ));
    }

    let mut injected = Vec::new();
    if !has_option(&scan, &["key"])
        && let Some(key) = infer_key(&left, &right, &base)
    {
        injected.push(OsString::from("--key"));
        injected.push(OsString::from(key));
    }
    let mut tail = injected;
    tail.extend(remaining);
    statkeel::run_from_args(engine_args(
        "statkeel",
        format,
        "compare",
        &[left, right],
        &tail,
    ))
}

fn diff_queries(
    baseline_file: Option<String>,
    candidate_file: Option<String>,
    base: &Path,
    remaining: Vec<OsString>,
    format: OutputFormat,
) -> i32 {
    let scan = scan_args(&remaining);
    let db = option_value(&scan, &["db", "dsn"])
        .map(str::to_string)
        .or_else(|| std::env::var("DATABASE_URL").ok())
        .or_else(|| {
            ProjectContext::discover(base)
                .ok()
                .flatten()
                .and_then(|context| context.db_url().map(str::to_string))
        });
    let Some(db) = db else {
        return emit_error(
            format,
            "E_MISSING_DB",
            "live SQL diff requires --db, DATABASE_URL, or an initialized .keel project; run `keel init <DB_URL>`",
        );
    };
    let positional = Vec::new();
    let mut tail = Vec::new();
    if let (Some(baseline), Some(candidate)) = (baseline_file, candidate_file) {
        tail.push(OsString::from("--baseline-query"));
        tail.push(OsString::from(baseline));
        tail.push(OsString::from("--candidate-query"));
        tail.push(OsString::from(candidate));
    }
    if !has_option(&scan, &["db", "dsn"]) {
        tail.push(OsString::from("--db"));
        tail.push(OsString::from(db));
    }
    tail.extend(remaining);
    statkeel::run_from_args(engine_args(
        "statkeel",
        format,
        "compare",
        &positional,
        &tail,
    ))
}

fn infer_key(left: &str, right: &str, base: &Path) -> Option<String> {
    let table = table_fragment(left).or_else(|| table_fragment(right))?;
    let context = ProjectContext::discover(base).ok().flatten()?;
    let graph = context.graph.as_ref()?;
    let keys = graph.primary_key_for(&table);
    (!keys.is_empty()).then(|| keys.join(","))
}

fn table_fragment(source: &str) -> Option<String> {
    source
        .split_once('#')
        .map(|(_, table)| table.trim().to_string())
        .filter(|table| !table.is_empty())
}

fn is_spreadsheet(path: &str) -> bool {
    matches!(
        extension(path).as_str(),
        "xlsx" | "xlsm" | "xls" | "xlsb" | "ods"
    )
}

fn is_schema_source(source: &str, base: &Path) -> bool {
    if source.contains('#') {
        return false;
    }
    if is_database_source(source) {
        return true;
    }
    if extension(source) != "json" {
        return false;
    }
    read_json(source, base).is_some_and(|value| {
        value.get("database").is_some()
            && value.get("tables").is_some()
            && value.get("schemas").is_some()
    })
}

fn is_contract(source: &str, base: &Path) -> bool {
    let ext = extension(source);
    if matches!(ext.as_str(), "yaml" | "yml") {
        return true;
    }
    if ext != "toml" {
        return false;
    }
    read_text(source, base)
        .is_some_and(|content| content.contains("[contract]") || content.contains("[[columns]]"))
}

fn is_drift_baseline(source: &str, base: &Path) -> bool {
    extension(source) == "json"
        && read_json(source, base)
            .and_then(|value| {
                value
                    .get("tool")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .is_some_and(|tool| tool == "driftkeel")
}

fn is_database_source(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    lower.starts_with("sqlite://")
        || lower.starts_with("postgres://")
        || lower.starts_with("postgresql://")
        || lower.starts_with("pg://")
        || matches!(
            Path::new(lower.split('#').next().unwrap_or(&lower))
                .extension()
                .and_then(|extension| extension.to_str()),
            Some("db" | "sqlite" | "sqlite3")
        )
}

fn extension(source: &str) -> String {
    Path::new(source.split('#').next().unwrap_or(source))
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn read_json(source: &str, base: &Path) -> Option<Value> {
    serde_json::from_str(&read_text(source, base)?).ok()
}

fn read_text(source: &str, base: &Path) -> Option<String> {
    let path = resolve_path(source, base);
    std::fs::read_to_string(path).ok()
}

fn resolve_path(source: &str, base: &Path) -> PathBuf {
    let path = PathBuf::from(source.split('#').next().unwrap_or(source));
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}
