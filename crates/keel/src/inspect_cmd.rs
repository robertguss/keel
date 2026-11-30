use crate::builtin::emit_payload;
use crate::cmdutil::{
    consume_option, consume_positional, emit_error, first_positional, format_name, remaining_args,
    resolve_input_path, scan_args, working_dir,
};
use keel_core::cli::OutputFormat;
use keel_graph::{DataGraph, ProjectContext};
use serde_json::{Value, json};
use sqlkeel::analyzer::{CheckConfig, analyze_sql_str};
use sqlkeel::cli::{DialectArg, FailOnArg};
use sqlkeel::rules::Severity;
use std::collections::{BTreeSet, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub fn inspect_command(args: &[OsString], format: OutputFormat) -> i32 {
    let scan = scan_args(args);
    let mut consumed = BTreeSet::new();
    consume_option(&scan, &mut consumed, &["dir"]);
    let base = working_dir(&scan);
    let Some(target) = first_positional(&scan).map(str::to_string) else {
        return inspect_project_graph(&base, format);
    };
    consume_positional(&scan, &mut consumed, 0);
    let remaining = remaining_args(&scan, &consumed);
    let lower = target.to_ascii_lowercase();
    let path_part = lower.split('#').next().unwrap_or(&lower);
    let extension = Path::new(path_part)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    if matches!(extension.as_str(), "xlsx" | "xlsm" | "xls" | "xlsb" | "ods") {
        let resolved = file_target(&target, &base);
        return sheetkeel::run_from_args(with_remaining(
            "sheetkeel",
            format,
            "inspect",
            &[resolved],
            &remaining,
        ));
    }

    if is_database_target(&target) {
        let has_table_or_query = target.contains('#')
            || scan_args(&remaining)
                .options
                .iter()
                .any(|option| matches!(option.key.as_str(), "table" | "query"));
        if has_table_or_query {
            return statkeel::run_from_args(with_remaining(
                "statkeel",
                format,
                "profile",
                &[target],
                &remaining,
            ));
        }
        return mapkeel::run_from_args(with_remaining(
            "mapkeel",
            format,
            "map",
            &[target],
            &remaining,
        ));
    }

    if extension == "sql" {
        return inspect_sql(&target, &base, format);
    }

    if target.ends_with(".keel.html") {
        return inspect_keel_html(&target, &base, format);
    }

    let resolved = resolve_input_path(&target, &base);
    if extension == "txt" && looks_like_lightgbm(&resolved) {
        return scorekeel::run_from_args(vec![
            OsString::from("scorekeel"),
            OsString::from("--format"),
            OsString::from(format_name(format)),
            OsString::from("inspect"),
            OsString::from(resolved.display().to_string()),
        ]);
    }

    if matches!(extension.as_str(), "yaml" | "yml") {
        return datakeel::run_from_args(with_remaining(
            "datakeel",
            format,
            "lint",
            &[resolved.display().to_string()],
            &remaining,
        ));
    }

    if extension == "toml" {
        return inspect_toml(&resolved, &remaining, format);
    }

    if extension == "json" {
        return inspect_json(&resolved, &remaining, format);
    }

    statkeel::run_from_args(with_remaining(
        "statkeel",
        format,
        "profile",
        &[resolved.display().to_string()],
        &remaining,
    ))
}

fn inspect_project_graph(base: &Path, format: OutputFormat) -> i32 {
    let context = match ProjectContext::discover(base) {
        Ok(Some(context)) => context,
        Ok(None) => {
            return emit_error(
                format,
                "E_NOT_INITIALIZED",
                "no keel project graph found; run `keel init <DB_URL>` or pass a target path/URL to inspect",
            );
        }
        Err(error) => return emit_error(format, "E_PROJECT", &error.to_string()),
    };
    let Some(graph) = context.graph else {
        return emit_error(
            format,
            "E_NOT_INITIALIZED",
            "no .keel/graph.json found; run `keel init <DB_URL>` or pass a target path/URL to inspect",
        );
    };
    emit_graph_overview(&graph, &context.root, format)
}

pub fn emit_graph_overview(graph: &DataGraph, root: &Path, format: OutputFormat) -> i32 {
    let payload = json!({
        "ok": true,
        "kind": "project_graph",
        "project_root": root.display().to_string(),
        "database": graph.database,
        "engine": graph.engine,
        "fingerprint": graph.source_fingerprint,
        "table_count": graph.tables.len(),
        "declared_fk_count": graph.declared_fks.len(),
        "inferred_fk_count": graph.inferred_fks.len(),
        "pii_column_count": graph.pii_columns.len(),
        "anomaly_count": graph.anomalies.len(),
        "tables": serde_json::to_value(&graph.tables).unwrap_or_else(|_| json!([])),
        "inferred_fks": serde_json::to_value(&graph.inferred_fks).unwrap_or_else(|_| json!([])),
        "pii_columns": serde_json::to_value(&graph.pii_columns).unwrap_or_else(|_| json!([])),
        "artifacts": serde_json::to_value(&graph.artifacts).unwrap_or_else(|_| json!({})),
    });
    let human = format!(
        "project graph {} | engine={} tables={} inferred_fks={} pii={} fingerprint={}\n",
        root.display(),
        graph.engine,
        graph.tables.len(),
        graph.inferred_fks.len(),
        graph.pii_columns.len(),
        graph.source_fingerprint
    );
    emit_payload(&payload, format, &human, &human);
    keel_core::envelope::EXIT_OK
}

fn inspect_sql(target: &str, base: &Path, format: OutputFormat) -> i32 {
    let path = resolve_input_path(target, base);
    let sql = match std::fs::read_to_string(&path) {
        Ok(sql) => sql,
        Err(error) => {
            return emit_error(
                format,
                "E_IO",
                &format!("failed reading {}: {error}", path.display()),
            );
        }
    };
    let discovery_root = path.parent().unwrap_or(base);
    let context = ProjectContext::discover(discovery_root)
        .ok()
        .flatten()
        .or_else(|| ProjectContext::discover(base).ok().flatten());
    let graph = context.as_ref().and_then(|context| context.graph.as_ref());
    let catalog = graph.map(DataGraph::to_sql_catalog).unwrap_or_default();
    let dialect = graph
        .map(|graph| dialect_for_engine(&graph.engine))
        .unwrap_or(DialectArg::Postgres);
    let config = CheckConfig {
        dialect,
        select: HashSet::new(),
        ignore: HashSet::new(),
        fail_on: FailOnArg::Error,
        max_diagnostics: 100,
    };
    let source_name = path.display().to_string();
    let diagnostics = analyze_sql_str(&source_name, &sql, &catalog, &config);
    let normalization_warnings = graph
        .map(|graph| graph.check_sql_normalization_hints(&sql))
        .unwrap_or_default();
    let error_count = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .count()
        + normalization_warnings.len();
    let payload = json!({
        "ok": error_count == 0,
        "kind": "sql",
        "target": source_name,
        "graph_grounded": graph.is_some(),
        "diagnostic_count": diagnostics.len(),
        "normalization_warnings": serde_json::to_value(&normalization_warnings).unwrap_or_else(|_| json!([])),
        "diagnostics": serde_json::to_value(&diagnostics).unwrap_or_else(|_| json!([])),
    });
    let human = format!(
        "sql inspect {} | graph_grounded={} diagnostics={} normalization_warnings={}\n",
        path.display(),
        graph.is_some(),
        diagnostics.len(),
        normalization_warnings.len()
    );
    emit_payload(&payload, format, &human, &human);
    if error_count == 0 {
        keel_core::envelope::EXIT_OK
    } else {
        keel_core::envelope::EXIT_CHECK_FAILED
    }
}

fn inspect_keel_html(target: &str, base: &Path, format: OutputFormat) -> i32 {
    let path = resolve_input_path(target, base);
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) => {
            return emit_error(
                format,
                "E_IO",
                &format!("failed reading {}: {error}", path.display()),
            );
        }
    };
    let receipt = extract_receipt(&raw);
    let payload = json!({
        "ok": true,
        "kind": "keel_html",
        "target": path.display().to_string(),
        "bytes": raw.len(),
        "has_receipt": receipt.is_some(),
        "receipt": receipt,
    });
    let human = format!(
        "keel html {} | bytes={} receipt={}\n",
        path.display(),
        raw.len(),
        payload["has_receipt"]
    );
    emit_payload(&payload, format, &human, &human);
    keel_core::envelope::EXIT_OK
}

fn inspect_toml(path: &Path, remaining: &[OsString], format: OutputFormat) -> i32 {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) => {
            return emit_error(
                format,
                "E_IO",
                &format!("failed reading {}: {error}", path.display()),
            );
        }
    };
    let target = path.display().to_string();
    if content.contains("[pipeline]") && content.contains("[[steps]]") {
        return runkeel::run_from_args(with_remaining(
            "runkeel",
            format,
            "plan",
            &[target],
            remaining,
        ));
    }
    if content.contains("[spec]") && content.contains("[spine]") {
        return feakeel::run_from_args(with_remaining(
            "feakeel",
            format,
            "validate",
            &[target],
            remaining,
        ));
    }
    if content.contains("[contract]") || content.contains("[[columns]]") {
        return datakeel::run_from_args(with_remaining(
            "datakeel",
            format,
            "lint",
            &[target],
            remaining,
        ));
    }
    let parsed = content.parse::<toml::Value>();
    let Ok(parsed) = parsed else {
        return emit_error(
            format,
            "E_CONFIG",
            &format!("invalid TOML at {}", path.display()),
        );
    };
    let data = serde_json::to_value(parsed).unwrap_or_else(|_| json!({}));
    let payload = json!({
        "ok": true,
        "kind": "toml",
        "target": target,
        "data": data,
    });
    let human = format!("toml inspect {}\n", path.display());
    emit_payload(&payload, format, &human, &human);
    keel_core::envelope::EXIT_OK
}

fn inspect_json(path: &Path, remaining: &[OsString], format: OutputFormat) -> i32 {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) => {
            return emit_error(
                format,
                "E_IO",
                &format!("failed reading {}: {error}", path.display()),
            );
        }
    };
    let value = serde_json::from_str::<Value>(&raw);
    let Ok(value) = value else {
        return emit_error(
            format,
            "E_JSON",
            &format!("invalid JSON at {}", path.display()),
        );
    };
    if value.get("source_fingerprint").is_some() && value.get("tables").is_some() {
        match serde_json::from_value::<DataGraph>(value) {
            Ok(graph) => {
                let parent = path.parent().unwrap_or_else(|| Path::new("."));
                let root = if parent.file_name().and_then(|name| name.to_str()) == Some(".keel") {
                    parent.parent().unwrap_or(parent).to_path_buf()
                } else {
                    parent.to_path_buf()
                };
                return emit_graph_overview(&graph, &root, format);
            }
            Err(error) => {
                return emit_error(format, "E_JSON", &format!("invalid project graph: {error}"));
            }
        }
    }
    if value.get("tool").and_then(Value::as_str) == Some("driftkeel") {
        let payload = json!({
            "ok": true,
            "kind": "drift_baseline",
            "target": path.display().to_string(),
            "source": value.get("source_name").cloned().unwrap_or(Value::Null),
            "row_count": value.get("row_count").cloned().unwrap_or(Value::Null),
            "columns_captured": value.get("columns").and_then(Value::as_object).map(|columns| columns.len()),
            "bins": value.get("bins").cloned().unwrap_or(Value::Null),
            "sha256": value.get("sha256").cloned().unwrap_or(Value::Null),
        });
        let human = format!("drift baseline inspect {}\n", path.display());
        emit_payload(&payload, format, &human, &human);
        return keel_core::envelope::EXIT_OK;
    }
    statkeel::run_from_args(with_remaining(
        "statkeel",
        format,
        "profile",
        &[path.display().to_string()],
        remaining,
    ))
}

fn with_remaining(
    binary: &str,
    format: OutputFormat,
    subcommand: &str,
    positional: &[String],
    remaining: &[OsString],
) -> Vec<OsString> {
    let mut forwarded = Vec::with_capacity(positional.len() + remaining.len() + 5);
    forwarded.push(OsString::from(binary));
    forwarded.push(OsString::from("--format"));
    forwarded.push(OsString::from(format_name(format)));
    forwarded.push(OsString::from(subcommand));
    forwarded.extend(positional.iter().map(OsString::from));
    forwarded.extend(remaining.iter().cloned());
    forwarded
}

fn file_target(target: &str, base: &Path) -> String {
    if target.contains("://") {
        target.to_string()
    } else {
        resolve_input_path(target, base).display().to_string()
    }
}

fn is_database_target(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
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

fn looks_like_lightgbm(path: &PathBuf) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|content| {
            content
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map(str::to_string)
        })
        .is_some_and(|line| line == "tree")
}

fn extract_receipt(html: &str) -> Option<Value> {
    let open = "<script type=\"application/keel-receipt+json\">";
    let close = "</script>";
    let start = html.find(open)? + open.len();
    let end = html[start..].find(close)? + start;
    serde_json::from_str(html[start..end].trim()).ok()
}

pub fn dialect_for_engine(engine: &str) -> DialectArg {
    if engine.eq_ignore_ascii_case("sqlite") {
        DialectArg::Sqlite
    } else {
        DialectArg::Postgres
    }
}
