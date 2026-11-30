use crate::builtin::emit_payload;
use crate::cmdutil::{
    consume_flag, consume_option, consume_positional, emit_error, engine_args, format_name,
    has_flag, has_option, option_value, remaining_args, scan_args,
};
use crate::inspect_cmd::dialect_for_engine;
use keel_core::cli::OutputFormat;
use keel_core::db::{DbKind, classify_db_url};
use keel_graph::ProjectContext;
use serde_json::{Value, json};
use sqlkeel::analyzer::{CheckConfig, analyze_sql_str};
use sqlkeel::cli::{DialectArg, FailOnArg};
use sqlkeel::rules::Severity as SqlSeverity;
use statkeel::audit::{AuditFinding, AuditOptions, FindingSeverity, audit_query};
use std::collections::{BTreeSet, HashSet};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

pub fn audit_command(args: &[OsString], format: OutputFormat) -> i32 {
    let Some(action) = args
        .first()
        .map(|value| value.to_string_lossy().to_string())
    else {
        return emit_error(
            format,
            "E_USAGE",
            "usage: keel audit <run|check|diff|skill|FILE.sql|--query SQL> [options]",
        );
    };
    match action.as_str() {
        "skill" | "check" => forward_auditkeel(args, format),
        "diff" => audit_diff(&args[1..], format),
        "run" => audit_run(&args[1..], format),
        _ => audit_run(args, format),
    }
}

fn forward_auditkeel(args: &[OsString], format: OutputFormat) -> i32 {
    let mut forwarded = Vec::with_capacity(args.len() + 3);
    forwarded.push(OsString::from("auditkeel"));
    forwarded.push(OsString::from("--format"));
    forwarded.push(OsString::from(format_name(format)));
    forwarded.extend(args.iter().cloned());
    auditkeel::run_from_args(forwarded)
}

fn audit_diff(args: &[OsString], format: OutputFormat) -> i32 {
    let scan = scan_args(args);
    if scan.positionals.len() < 2 {
        return emit_error(
            format,
            "E_USAGE",
            "usage: keel audit diff <old.sql> <new.sql> [--db URL] [--key COL] [--fail-on-drift]",
        );
    }
    let mut consumed = BTreeSet::new();
    consume_option(&scan, &mut consumed, &["dir"]);
    consume_positional(&scan, &mut consumed, 0);
    consume_positional(&scan, &mut consumed, 1);
    let old_file = scan.positionals[0].1.clone();
    let new_file = scan.positionals[1].1.clone();
    let base = option_value(&scan, &["dir"])
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let db = option_value(&scan, &["db", "dsn"])
        .map(str::to_string)
        .or_else(|| std::env::var("DATABASE_URL").ok())
        .or_else(|| {
            ProjectContext::discover(&base)
                .ok()
                .flatten()
                .and_then(|context| context.db_url().map(str::to_string))
        });
    let Some(db) = db else {
        return emit_error(
            format,
            "E_MISSING_DB",
            "audit diff requires --db, DATABASE_URL, or an initialized .keel project",
        );
    };

    if classify_db_url(&db) == DbKind::Postgres {
        let mut tail = Vec::new();
        if !has_option(&scan, &["db", "dsn"]) {
            tail.push(OsString::from("--db"));
            tail.push(OsString::from(db));
        }
        tail.extend(remaining_args(&scan, &consumed));
        return auditkeel::run_from_args(engine_args(
            "auditkeel",
            format,
            "diff",
            &[old_file, new_file],
            &tail,
        ));
    }

    if has_flag(&scan, &["fail-on-drift"]) {
        consume_flag(&scan, &mut consumed, &["fail-on-drift"]);
    }
    let mut tail = Vec::new();
    if !has_option(&scan, &["db", "dsn"]) {
        tail.push(OsString::from("--db"));
        tail.push(OsString::from(db));
    }
    tail.push(OsString::from("--baseline-query"));
    tail.push(OsString::from(old_file));
    tail.push(OsString::from("--candidate-query"));
    tail.push(OsString::from(new_file));
    if has_flag(&scan, &["fail-on-drift"]) {
        tail.push(OsString::from("--fail-on-row-diff"));
    }
    tail.extend(remaining_args(&scan, &consumed));
    statkeel::run_from_args(engine_args("statkeel", format, "compare", &[], &tail))
}

#[derive(Debug, Default)]
struct AuditRunArgs {
    sql_file: Option<String>,
    query: Option<String>,
    db: Option<String>,
    rules: Option<String>,
    assertions: Vec<String>,
    trace_key: Option<String>,
    key: Option<String>,
    max_fanout: f64,
    max_drop_pct: f64,
    samples: usize,
    timeout_secs: u64,
    strict: bool,
    fail_on: String,
    html: Option<String>,
    dir: Option<String>,
    offline: bool,
}

fn audit_run(args: &[OsString], format: OutputFormat) -> i32 {
    let parsed = match parse_audit_run_args(args) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let cwd = parsed
        .dir
        .as_ref()
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let context = match ProjectContext::discover(&cwd) {
        Ok(context) => context,
        Err(error) => return emit_error(format, "E_PROJECT", &error.to_string()),
    };
    let (source_name, sql) = match read_audit_sql(&parsed, &cwd) {
        Ok(result) => result,
        Err(error) => return emit_error(format, "E_IO", &error),
    };

    let explicit_rules = parsed.rules.clone();
    let rules_path = explicit_rules.or_else(|| {
        context.as_ref().and_then(|context| {
            context.rules_file().and_then(|path| {
                let display = path.display().to_string();
                statkeel::audit::load_rules(&display).ok().map(|_| display)
            })
        })
    });
    let rules_hydrated = parsed.rules.is_none() && rules_path.is_some();
    let configured_db = parsed
        .db
        .clone()
        .or_else(|| std::env::var("DATABASE_URL").ok())
        .or_else(|| {
            context
                .as_ref()
                .and_then(|context| context.db_url().map(str::to_string))
        });
    let db_hydrated =
        parsed.db.is_none() && std::env::var("DATABASE_URL").is_err() && configured_db.is_some();
    let db = if parsed.offline { None } else { configured_db };
    let graph = context.as_ref().and_then(|context| context.graph.as_ref());
    let dialect = db.as_deref().map_or_else(
        || {
            graph
                .map(|graph| dialect_for_engine(&graph.engine))
                .unwrap_or(DialectArg::Postgres)
        },
        |url| {
            if classify_db_url(url) == DbKind::Sqlite {
                DialectArg::Sqlite
            } else {
                DialectArg::Postgres
            }
        },
    );
    let check_cfg = CheckConfig {
        dialect,
        select: HashSet::new(),
        ignore: HashSet::new(),
        fail_on: FailOnArg::Error,
        max_diagnostics: 100,
    };
    let graph_diagnostics = graph
        .map(|graph| analyze_sql_str(&source_name, &sql, &graph.to_sql_catalog(), &check_cfg))
        .unwrap_or_default();
    let graph_has_errors = graph_diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == SqlSeverity::Error);
    let live_db = if graph_has_errors { None } else { db.clone() };
    let opts = AuditOptions {
        db: live_db,
        rules_path,
        max_fanout: parsed.max_fanout,
        max_drop_pct: parsed.max_drop_pct,
        samples: parsed.samples,
        timeout_secs: parsed.timeout_secs,
        strict: parsed.strict,
        assertions: parsed.assertions,
        trace_key: parsed.trace_key.or(parsed.key),
    };
    let mut report = match audit_query(&sql, &opts) {
        Ok(report) => report,
        Err(error) => return emit_error(format, "E_AUDIT", &error.to_string()),
    };

    for diagnostic in graph_diagnostics {
        report.findings.push(AuditFinding {
            code: diagnostic.code.to_string(),
            category: "graph_schema".to_string(),
            severity: match diagnostic.severity {
                SqlSeverity::Error => FindingSeverity::High,
                SqlSeverity::Warning => FindingSeverity::Medium,
            },
            message: format!(
                "{} ({}:{}:{})",
                diagnostic.message, diagnostic.file, diagnostic.line, diagnostic.column
            ),
            fix_hint: diagnostic.fix_hint,
        });
    }
    if let Some(graph) = graph {
        for warning in graph.check_sql_normalization_hints(&sql) {
            report.findings.push(AuditFinding {
                code: "G001_JOIN_NORMALIZATION".to_string(),
                category: "graph_fk".to_string(),
                severity: FindingSeverity::High,
                message: warning.message,
                fix_hint: warning.fix_hint,
            });
        }
    }
    report
        .findings
        .sort_by_key(|finding| match finding.severity {
            FindingSeverity::High => 0,
            FindingSeverity::Medium => 1,
            FindingSeverity::Info => 2,
        });
    report.high_count = report
        .findings
        .iter()
        .filter(|finding| finding.severity == FindingSeverity::High)
        .count();
    report.medium_count = report
        .findings
        .iter()
        .filter(|finding| finding.severity == FindingSeverity::Medium)
        .count();
    report.info_count = report
        .findings
        .iter()
        .filter(|finding| finding.severity == FindingSeverity::Info)
        .count();
    let any_assertion_failed = report.assertions.iter().any(|assertion| !assertion.passed);
    report.verdict = if report.high_count > 0 || any_assertion_failed {
        "FAIL"
    } else if report.medium_count > 0 {
        "WARN"
    } else {
        "PASS"
    }
    .to_string();
    report.ok = match parsed.fail_on.as_str() {
        "none" => true,
        "warn" => report.high_count == 0 && !any_assertion_failed && report.medium_count == 0,
        _ => {
            report.high_count == 0
                && !any_assertion_failed
                && (!parsed.strict || report.medium_count == 0)
        }
    };

    if let Some(html) = &parsed.html {
        let rendered = statkeel::html::render_audit_html(&report);
        let path = PathBuf::from(html);
        if let Err(error) = std::fs::write(&path, rendered) {
            return emit_error(
                format,
                "E_IO",
                &format!("failed writing {}: {error}", path.display()),
            );
        }
    }

    let report_db_hydrated = db.is_some() && db_hydrated;
    let mut payload = serde_json::to_value(&report).unwrap_or_else(|_| json!({"ok":false}));
    if let Value::Object(object) = &mut payload {
        object.insert(
            "hydrated".to_string(),
            json!({
                "db": report_db_hydrated,
                "rules": rules_hydrated,
                "graph_grounded": graph.is_some(),
            }),
        );
    }
    let human = format!(
        "keel audit: {} | high={} medium={} info={} waterfall_steps={} hydrated_db={} hydrated_rules={} graph_grounded={}\n",
        report.verdict,
        report.high_count,
        report.medium_count,
        report.info_count,
        report.waterfall.len(),
        report_db_hydrated,
        rules_hydrated,
        graph.is_some()
    );
    emit_payload(&payload, format, &human, &human);
    if report.ok {
        keel_core::envelope::EXIT_OK
    } else {
        keel_core::envelope::EXIT_CHECK_FAILED
    }
}

fn parse_audit_run_args(args: &[OsString]) -> Result<AuditRunArgs, String> {
    let mut parsed = AuditRunArgs {
        max_fanout: 1.0,
        max_drop_pct: 20.0,
        samples: 3,
        timeout_secs: 15,
        fail_on: "error".to_string(),
        ..AuditRunArgs::default()
    };
    let mut index = 0;
    while index < args.len() {
        let text = args[index].to_string_lossy().to_string();
        if text == "--strict" {
            parsed.strict = true;
        } else if text == "--offline" {
            parsed.offline = true;
        } else if let Some(raw) = text.strip_prefix("--") {
            let (key, inline) = raw
                .split_once('=')
                .map_or((raw, None), |(key, value)| (key, Some(value.to_string())));
            if matches!(key, "strict" | "offline") && inline.is_some() {
                return Err(format!("--{key} does not accept a value"));
            }
            let value = if let Some(value) = inline {
                value
            } else {
                index += 1;
                let Some(value) = args.get(index) else {
                    return Err(format!("missing value for --{key}"));
                };
                value.to_string_lossy().to_string()
            };
            match key {
                "query" | "sql" => parsed.query = Some(value),
                "db" | "dsn" => parsed.db = Some(value),
                "rules" => parsed.rules = Some(value),
                "assert" => parsed.assertions.push(value),
                "trace-key" => parsed.trace_key = Some(value),
                "key" => parsed.key = Some(value),
                "max-fanout" => {
                    parsed.max_fanout = parse_f64(&value, key)?;
                }
                "max-drop-pct" => {
                    parsed.max_drop_pct = parse_f64(&value, key)?;
                }
                "samples" | "spot-checks" => {
                    parsed.samples = parse_usize(&value, key)?;
                }
                "timeout-secs" => {
                    parsed.timeout_secs = parse_u64(&value, key)?;
                }
                "fail-on" => {
                    if !matches!(value.as_str(), "error" | "warn" | "none") {
                        return Err("invalid --fail-on value; use error, warn, or none".to_string());
                    }
                    parsed.fail_on = value;
                }
                "html" => parsed.html = Some(value),
                "dir" => parsed.dir = Some(value),
                _ => return Err(format!("unknown option --{key}")),
            }
        } else if parsed.sql_file.is_none() {
            parsed.sql_file = Some(text);
        } else {
            return Err("only one SQL file positional argument is supported".to_string());
        }
        index += 1;
    }
    if parsed.sql_file.is_some() && parsed.query.is_some() {
        return Err("pass either a SQL file or --query/--sql, not both".to_string());
    }
    if parsed.sql_file.is_none() && parsed.query.is_none() {
        return Err("provide a SQL file, `-`, --query, or --sql".to_string());
    }
    Ok(parsed)
}

fn parse_f64(value: &str, key: &str) -> Result<f64, String> {
    value
        .parse::<f64>()
        .map_err(|_| format!("invalid numeric value for --{key}"))
}

fn parse_usize(value: &str, key: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .map_err(|_| format!("invalid numeric value for --{key}"))
}

fn parse_u64(value: &str, key: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .map_err(|_| format!("invalid numeric value for --{key}"))
}

fn read_audit_sql(parsed: &AuditRunArgs, cwd: &Path) -> Result<(String, String), String> {
    if let Some(query) = &parsed.query {
        return Ok(("<inline>".to_string(), query.clone()));
    }
    let Some(file) = &parsed.sql_file else {
        return Err("provide a SQL file, `-`, --query, or --sql".to_string());
    };
    if file == "-" {
        let mut sql = String::new();
        std::io::stdin()
            .read_to_string(&mut sql)
            .map_err(|error| format!("failed reading SQL from stdin: {error}"))?;
        return Ok(("<stdin>".to_string(), sql));
    }
    let path = {
        let path = PathBuf::from(file);
        if path.is_absolute() {
            path
        } else {
            cwd.join(path)
        }
    };
    let sql = std::fs::read_to_string(&path)
        .map_err(|error| format!("failed reading {}: {error}", path.display()))?;
    Ok((path.display().to_string(), sql))
}
