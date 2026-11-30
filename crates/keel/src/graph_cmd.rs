use crate::builtin::emit_payload;
use keel_core::cli::{OutputFormat, ResolvedFormat};
use keel_graph::{
    BuildOptions, DataGraph, GraphError, ProjectConfig, ProjectContext, ProjectMeta, config_path,
    find_project_root, graph_path, mask_config_path,
};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
struct ParsedArgs {
    positional: Vec<String>,
    values: std::collections::HashMap<String, String>,
    flags: HashSet<String>,
}

fn parse_args(
    args: &[OsString],
    value_keys: &[&str],
    flag_keys: &[&str],
) -> Result<ParsedArgs, String> {
    let value_keys = value_keys.iter().copied().collect::<HashSet<_>>();
    let flag_keys = flag_keys.iter().copied().collect::<HashSet<_>>();
    let mut parsed = ParsedArgs::default();
    let mut index = 0;
    while index < args.len() {
        let text = args[index].to_string_lossy().to_string();
        if let Some(raw) = text.strip_prefix("--") {
            let (key, inline_value) = raw
                .split_once('=')
                .map_or((raw, None), |(key, value)| (key, Some(value.to_string())));
            if value_keys.contains(key) {
                if let Some(value) = inline_value {
                    parsed.values.insert(key.to_string(), value);
                } else {
                    let Some(value) = args.get(index + 1) else {
                        return Err(format!("missing value for --{key}"));
                    };
                    parsed
                        .values
                        .insert(key.to_string(), value.to_string_lossy().to_string());
                    index += 1;
                }
            } else if flag_keys.contains(key) {
                if inline_value.is_some() {
                    return Err(format!("--{key} does not accept a value"));
                }
                parsed.flags.insert(key.to_string());
            } else {
                return Err(format!("unknown option --{key}"));
            }
        } else {
            parsed.positional.push(text);
        }
        index += 1;
    }
    Ok(parsed)
}

fn option_value<'a>(parsed: &'a ParsedArgs, first: &str, second: &str) -> Option<&'a str> {
    parsed
        .values
        .get(first)
        .or_else(|| parsed.values.get(second))
        .map(String::as_str)
}

fn csv_values(raw: Option<&str>) -> Vec<String> {
    raw.map(|value| {
        value
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect()
    })
    .unwrap_or_default()
}

fn parse_usize(parsed: &ParsedArgs, key: &str, default: usize) -> Result<usize, String> {
    parsed
        .values
        .get(key)
        .map(|value| {
            value
                .parse::<usize>()
                .map_err(|_| format!("invalid numeric value for --{key}"))
        })
        .unwrap_or(Ok(default))
}

fn parse_u64(parsed: &ParsedArgs, key: &str, default: u64) -> Result<u64, String> {
    parsed
        .values
        .get(key)
        .map(|value| {
            value
                .parse::<u64>()
                .map_err(|_| format!("invalid numeric value for --{key}"))
        })
        .unwrap_or(Ok(default))
}

fn parse_f64(parsed: &ParsedArgs, key: &str, default: f64) -> Result<f64, String> {
    parsed
        .values
        .get(key)
        .map(|value| {
            value
                .parse::<f64>()
                .map_err(|_| format!("invalid numeric value for --{key}"))
        })
        .unwrap_or(Ok(default))
}

fn working_dir(parsed: &ParsedArgs) -> PathBuf {
    parsed
        .values
        .get("dir")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn canonical_or_original(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn emit_error(format: OutputFormat, code: &str, message: &str) -> i32 {
    match format.resolve() {
        ResolvedFormat::Agent | ResolvedFormat::Json => {
            eprintln!(
                "{}",
                serde_json::to_string(&json!({"ok":false,"code":code,"message":message}))
                    .unwrap_or_else(|_| "{\"ok\":false}".to_string())
            );
        }
        _ => eprintln!("{message}"),
    }
    keel_core::envelope::EXIT_ERROR
}

fn graph_error(format: OutputFormat, error: &GraphError) -> i32 {
    let code = match error {
        GraphError::Io { .. } => "E_IO",
        GraphError::Config { .. } | GraphError::Json { .. } => "E_CONFIG",
        GraphError::Map(_) => "E_SCHEMA",
        GraphError::Mask(_) => "E_MASK",
        GraphError::NotInitialized => "E_NOT_INITIALIZED",
        GraphError::MissingDb => "E_MISSING_DB",
    };
    emit_error(format, code, &error.to_string())
}

pub fn init_command(args: &[OsString], format: OutputFormat) -> i32 {
    let parsed = match parse_args(
        args,
        &[
            "dir",
            "name",
            "schema",
            "exclude-schema",
            "min-coverage",
            "sample-limit",
            "timeout-secs",
            "db",
            "dsn",
        ],
        &["views", "no-discover-fks", "no-pii-scan", "force"],
    ) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    if parsed.positional.len() > 1 {
        return emit_error(
            format,
            "E_USAGE",
            "usage: keel init [DB_URL] [--dir <DIR>] [--force]",
        );
    }
    let root = canonical_or_original(&working_dir(&parsed));
    let config_file = config_path(&root);
    if config_file.exists() && !parsed.flags.contains("force") {
        return emit_error(
            format,
            "E_ALREADY_INITIALIZED",
            "keel project already initialized; use --force to overwrite .keel/keel.toml and graph.json",
        );
    }
    let db_url = parsed
        .positional
        .first()
        .map(String::as_str)
        .or_else(|| option_value(&parsed, "db", "dsn"))
        .map(str::to_string)
        .or_else(|| std::env::var("DATABASE_URL").ok());
    let Some(db_url) = db_url else {
        return graph_error(format, &GraphError::MissingDb);
    };
    let name = parsed.values.get("name").cloned().unwrap_or_else(|| {
        root.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("keel-project")
            .to_string()
    });
    let min_coverage = match parse_f64(&parsed, "min-coverage", 60.0) {
        Ok(value) => value,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let sample_limit = match parse_usize(&parsed, "sample-limit", 5000) {
        Ok(value) => value,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let timeout_secs = match parse_u64(&parsed, "timeout-secs", 30) {
        Ok(value) => value,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let config = ProjectConfig {
        project: ProjectMeta { name },
        database: keel_graph::DatabaseSection {
            url: db_url.clone(),
            include_schemas: csv_values(parsed.values.get("schema").map(String::as_str)),
            exclude_schemas: csv_values(parsed.values.get("exclude-schema").map(String::as_str)),
            include_views: parsed.flags.contains("views"),
            timeout_secs,
        },
        discovery: keel_graph::DiscoveryConfig {
            discover_fks: !parsed.flags.contains("no-discover-fks"),
            min_coverage,
            sample_limit,
            scan_pii: !parsed.flags.contains("no-pii-scan"),
            pii_sample_rows: 1000,
        },
        paths: keel_graph::ProjectPaths::default(),
    };
    let opts = BuildOptions::from(&config);
    let graph = match keel_graph::build_graph(&db_url, &root, &opts) {
        Ok(graph) => graph,
        Err(error) => return graph_error(format, &error),
    };
    if let Err(error) = config.save(&config_file) {
        return graph_error(format, &error);
    }
    let graph_file = graph_path(&root);
    if let Err(error) = graph.save(&graph_file) {
        return graph_error(format, &error);
    }
    let mask_file = mask_config_path(&root);
    let should_write_mask =
        !graph.pii_columns.is_empty() && (!mask_file.exists() || parsed.flags.contains("force"));
    let mut mask_written = false;
    if should_write_mask {
        if let Err(source) = std::fs::write(&mask_file, graph.render_mask_toml()) {
            return graph_error(
                format,
                &GraphError::Io {
                    path: mask_file,
                    source,
                },
            );
        }
        mask_written = true;
    }
    let payload = init_payload(&root, &graph, mask_written.then_some(mask_file));
    let human = format!(
        "initialized keel project at {} | tables={} declared_fks={} inferred_fks={} pii={} fingerprint={}\n",
        root.display(),
        graph.tables.len(),
        graph.declared_fks.len(),
        graph.inferred_fks.len(),
        graph.pii_columns.len(),
        graph.source_fingerprint
    );
    emit_payload(&payload, format, &human, &human);
    keel_core::envelope::EXIT_OK
}

fn init_payload(root: &Path, graph: &DataGraph, mask_file: Option<PathBuf>) -> Value {
    json!({
        "ok": true,
        "project_root": root.display().to_string(),
        "config_path": config_path(root).display().to_string(),
        "graph_path": graph_path(root).display().to_string(),
        "mask_config_path": mask_file.map(|path| path.display().to_string()),
        "database": graph.database,
        "engine": graph.engine,
        "fingerprint": graph.source_fingerprint,
        "table_count": graph.tables.len(),
        "declared_fk_count": graph.declared_fks.len(),
        "inferred_fk_count": graph.inferred_fks.len(),
        "pii_column_count": graph.pii_columns.len(),
        "anomaly_count": graph.anomalies.len(),
        "artifacts": graph.artifacts,
    })
}

pub fn graph_command(args: &[OsString], format: OutputFormat) -> i32 {
    let Some(action) = args
        .first()
        .map(|value| value.to_string_lossy().to_string())
    else {
        return emit_error(
            format,
            "E_USAGE",
            "usage: keel graph <show|refresh|verify> [options]",
        );
    };
    let rest = &args[1..];
    match action.as_str() {
        "show" => graph_show(rest, format),
        "refresh" => graph_refresh(rest, format),
        "verify" => graph_verify(rest, format),
        _ => emit_error(
            format,
            "E_USAGE",
            &format!("unknown graph action '{action}'; use show, refresh, or verify"),
        ),
    }
}

fn graph_show(args: &[OsString], format: OutputFormat) -> i32 {
    let parsed = match parse_args(args, &["dir", "section"], &[]) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let section = parsed
        .values
        .get("section")
        .map(String::as_str)
        .unwrap_or("all");
    if !matches!(
        section,
        "all" | "schemas" | "tables" | "fks" | "inferred" | "pii" | "anomalies" | "artifacts"
    ) {
        return emit_error(
            format,
            "E_USAGE",
            "invalid graph section; use all, schemas, tables, fks, inferred, pii, anomalies, or artifacts",
        );
    }
    let context = match load_context(&parsed, format) {
        Ok(context) => context,
        Err(code) => return code,
    };
    let Some(graph) = context.graph else {
        return graph_error(format, &GraphError::NotInitialized);
    };
    let data = match section {
        "all" => serde_json::to_value(&graph).unwrap_or_else(|_| json!({})),
        "schemas" => json!({"schemas": graph.schemas}),
        "tables" => json!({"tables": graph.tables}),
        "fks" => json!({"declared_fks": graph.declared_fks}),
        "inferred" => json!({"inferred_fks": graph.inferred_fks}),
        "pii" => json!({"pii_columns": graph.pii_columns}),
        "anomalies" => json!({"anomalies": graph.anomalies}),
        "artifacts" => json!({"artifacts": graph.artifacts}),
        _ => json!({}),
    };
    let payload = json!({
        "ok": true,
        "project_root": context.root.display().to_string(),
        "section": section,
        "data": data,
    });
    let human = format!(
        "graph {} | tables={} inferred_fks={} pii={} fingerprint={}\n",
        section,
        graph.tables.len(),
        graph.inferred_fks.len(),
        graph.pii_columns.len(),
        graph.source_fingerprint
    );
    emit_payload(&payload, format, &human, &human);
    keel_core::envelope::EXIT_OK
}

fn graph_refresh(args: &[OsString], format: OutputFormat) -> i32 {
    let parsed = match parse_args(args, &["dir", "db", "dsn"], &["update-mask"]) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let context = match load_context(&parsed, format) {
        Ok(context) => context,
        Err(code) => return code,
    };
    let db_override = option_value(&parsed, "db", "dsn").map(str::to_string);
    let db_url = db_override.or_else(|| {
        context
            .config
            .as_ref()
            .map(|config| config.database.url.clone())
    });
    let Some(db_url) = db_url else {
        return graph_error(format, &GraphError::MissingDb);
    };
    let opts = context
        .config
        .as_ref()
        .map(BuildOptions::from)
        .unwrap_or_default();
    let old_fingerprint = context
        .graph
        .as_ref()
        .map(|graph| graph.source_fingerprint.clone());
    let graph = match keel_graph::build_graph(&db_url, &context.root, &opts) {
        Ok(graph) => graph,
        Err(error) => return graph_error(format, &error),
    };
    let graph_file = graph_path(&context.root);
    if let Err(error) = graph.save(&graph_file) {
        return graph_error(format, &error);
    }
    let mut mask_written = false;
    if parsed.flags.contains("update-mask") && !graph.pii_columns.is_empty() {
        let mask_file = mask_config_path(&context.root);
        if let Err(source) = std::fs::write(&mask_file, graph.render_mask_toml()) {
            return graph_error(
                format,
                &GraphError::Io {
                    path: mask_file,
                    source,
                },
            );
        }
        mask_written = true;
    }
    let payload = json!({
        "ok": true,
        "project_root": context.root.display().to_string(),
        "graph_path": graph_file.display().to_string(),
        "mask_config_path": mask_written.then(|| mask_config_path(&context.root).display().to_string()),
        "fingerprint": graph.source_fingerprint,
        "fingerprint_changed": old_fingerprint.is_some_and(|old| old != graph.source_fingerprint),
        "table_count": graph.tables.len(),
        "declared_fk_count": graph.declared_fks.len(),
        "inferred_fk_count": graph.inferred_fks.len(),
        "pii_column_count": graph.pii_columns.len(),
        "anomaly_count": graph.anomalies.len(),
        "artifacts": graph.artifacts,
    });
    let human = format!(
        "refreshed graph | fingerprint={} tables={} inferred_fks={} pii={}\n",
        graph.source_fingerprint,
        graph.tables.len(),
        graph.inferred_fks.len(),
        graph.pii_columns.len()
    );
    emit_payload(&payload, format, &human, &human);
    keel_core::envelope::EXIT_OK
}

fn graph_verify(args: &[OsString], format: OutputFormat) -> i32 {
    let parsed = match parse_args(
        args,
        &["dir", "db", "dsn"],
        &["fail-on-breaking", "fail-on-any"],
    ) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let context = match load_context(&parsed, format) {
        Ok(context) => context,
        Err(code) => return code,
    };
    let Some(existing) = context.graph else {
        return graph_error(format, &GraphError::NotInitialized);
    };
    let db_override = option_value(&parsed, "db", "dsn").map(str::to_string);
    let db_url = db_override.or_else(|| {
        context
            .config
            .as_ref()
            .map(|config| config.database.url.clone())
    });
    let Some(db_url) = db_url else {
        return graph_error(format, &GraphError::MissingDb);
    };
    let opts = context
        .config
        .as_ref()
        .map(BuildOptions::from)
        .unwrap_or_default();
    let report = match keel_graph::verify_graph(
        &existing,
        &db_url,
        &context.root,
        &opts,
        parsed.flags.contains("fail-on-breaking"),
        parsed.flags.contains("fail-on-any"),
    ) {
        Ok(report) => report,
        Err(error) => return graph_error(format, &error),
    };
    let payload = serde_json::to_value(&report).unwrap_or_else(|_| json!({"ok":false}));
    let human = format!(
        "graph verify: ok={} breaking={} non_breaking={} added_tables={} removed_tables={}\n",
        report.ok,
        report.breaking_change_count,
        report.non_breaking_change_count,
        report.added_tables.len(),
        report.removed_tables.len()
    );
    emit_payload(&payload, format, &human, &human);
    if report.ok {
        keel_core::envelope::EXIT_OK
    } else {
        keel_core::envelope::EXIT_CHECK_FAILED
    }
}

fn load_context(parsed: &ParsedArgs, format: OutputFormat) -> Result<ProjectContext, i32> {
    let cwd = working_dir(parsed);
    let root = if parsed.values.contains_key("dir") {
        Some(canonical_or_original(&cwd))
    } else {
        find_project_root(&cwd)
    };
    let Some(root) = root else {
        return Err(graph_error(format, &GraphError::NotInitialized));
    };
    let keel_config = config_path(&root);
    let config_file = if keel_config.is_file() {
        keel_config
    } else {
        root.join("keel.toml")
    };
    let config = if config_file.is_file() {
        match ProjectConfig::load(&config_file) {
            Ok(config) => Some(config),
            Err(error) => return Err(graph_error(format, &error)),
        }
    } else {
        None
    };
    let graph_file = graph_path(&root);
    let graph = if graph_file.is_file() {
        match DataGraph::load(&graph_file) {
            Ok(graph) => Some(graph),
            Err(error) => return Err(graph_error(format, &error)),
        }
    } else {
        None
    };
    Ok(ProjectContext {
        root,
        config,
        graph,
    })
}
