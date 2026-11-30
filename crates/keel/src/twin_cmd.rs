use crate::builtin::emit_payload;
use crate::cmdutil::{emit_error, resolve_input_path};
use keel_core::cli::OutputFormat;
use keel_graph::ProjectContext;
use keel_twin::{AroundTarget, TwinMode, TwinOptions, create_twin, verify_twin};
use maskkeel::config::MaskConfig;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::str::FromStr;

const DEFAULT_DEV_SALT: &str = "keel-twin-default-dev-salt";

#[derive(Debug, Default)]
struct TwinCliArgs {
    positionals: Vec<String>,
    values: HashMap<String, String>,
    around: Vec<String>,
    schemas: Vec<String>,
    exclude_schemas: Vec<String>,
    flags: HashSet<String>,
}

pub fn twin_command(args: &[OsString], format: OutputFormat) -> i32 {
    if args
        .first()
        .is_some_and(|first| matches!(first.to_string_lossy().as_ref(), "--help" | "-h"))
    {
        print_twin_help();
        return keel_core::envelope::EXIT_OK;
    }
    if let Some(first) = args.first() {
        let head = first.to_string_lossy();
        if head == "verify" {
            return twin_verify(&args[1..], format);
        }
        if head == "create" {
            return twin_create(&args[1..], format);
        }
    }
    twin_create(args, format)
}

fn twin_create(args: &[OsString], format: OutputFormat) -> i32 {
    let parsed = match parse_twin_args(args) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    if parsed.flags.contains("help") {
        print_twin_help();
        return keel_core::envelope::EXIT_OK;
    }

    let base = parsed
        .values
        .get("dir")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let context = ProjectContext::discover(&base).ok().flatten();

    let source_raw = parsed
        .positionals
        .first()
        .cloned()
        .or_else(|| parsed.values.get("db").cloned())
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
    let Some(source_raw) = source_raw else {
        return emit_error(
            format,
            "E_MISSING_DB",
            "keel twin requires a source DB URL, --db, DATABASE_URL, or an initialized .keel project",
        );
    };
    let source = resolve_db_source(&source_raw, &base, context.as_ref());

    let Some(out_raw) = parsed.values.get("out") else {
        return emit_error(
            format,
            "E_USAGE",
            "usage: keel twin [SOURCE] --out <TWIN.db> [--rows N] [--around table.col=val] [--hops N] [--peers M] [--receipt FILE.keel.html]",
        );
    };
    let output = resolve_output_spec(out_raw, &base);

    let rows_per_table = match parse_opt_usize(&parsed, "rows") {
        Ok(val) => val,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let sample_pct = match parse_opt_f64(&parsed, "sample") {
        Ok(val) => val,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let seed = match parse_opt_u64(&parsed, "seed") {
        Ok(val) => val.unwrap_or(42),
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let hops = match parse_opt_usize(&parsed, "hops") {
        Ok(val) => val.unwrap_or(2),
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let peers = match parse_opt_usize(&parsed, "peers") {
        Ok(val) => val.unwrap_or(5),
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let lookup_threshold = match parse_opt_usize(&parsed, "lookup-threshold") {
        Ok(val) => val.unwrap_or(200),
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let date_shift_days = match parse_opt_i64(&parsed, "date-shift-days") {
        Ok(val) => val,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let timeout_secs = match parse_opt_u64(&parsed, "timeout-secs") {
        Ok(val) => val.unwrap_or(30),
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };

    let mut around = Vec::with_capacity(parsed.around.len());
    for raw in &parsed.around {
        match AroundTarget::from_str(raw) {
            Ok(target) => around.push(target),
            Err(error) => return emit_error(format, error.code(), &error.to_string()),
        }
    }

    let explicit_salt = parsed
        .values
        .get("salt")
        .cloned()
        .or_else(|| std::env::var("MASKKEEL_SALT").ok())
        .filter(|val| !val.trim().is_empty());
    let salt = match explicit_salt {
        Some(value) => value,
        None if parsed.flags.contains("require-salt") => {
            return emit_error(
                format,
                "E_CONFIG",
                "missing required HMAC salt (--salt or MASKKEEL_SALT)",
            );
        }
        None => DEFAULT_DEV_SALT.to_string(),
    };

    let explicit_mask_path = parsed
        .values
        .get("mask-config")
        .or_else(|| parsed.values.get("config"))
        .map(|raw| resolve_input_path(raw, &base));
    let (mask_config, mask_config_hydrated) = if let Some(path) = explicit_mask_path {
        match MaskConfig::load(&path.display().to_string()) {
            Ok(cfg) => (Some(cfg), false),
            Err(error) => return emit_error(format, "E_CONFIG", &error.to_string()),
        }
    } else if let Some(path) = context.as_ref().and_then(ProjectContext::mask_config_file) {
        match MaskConfig::load(&path.display().to_string()) {
            Ok(cfg) => (Some(cfg), true),
            Err(error) => return emit_error(format, "E_CONFIG", &error.to_string()),
        }
    } else {
        (None, false)
    };

    let graph = context.as_ref().and_then(|ctx| ctx.graph.clone());
    let graph_hydrated = graph.is_some();
    let receipt_html = parsed
        .values
        .get("receipt")
        .or_else(|| parsed.values.get("html"))
        .map(|raw| resolve_input_path(raw, &base));

    let mut opts = TwinOptions::new(source, output);
    opts.rows_per_table = rows_per_table;
    opts.sample_pct = sample_pct;
    opts.seed = seed;
    opts.preserve_edge_cases = !parsed.flags.contains("no-edge-cases");
    opts.around = around;
    opts.hops = hops;
    opts.peers = peers;
    opts.lookup_threshold = lookup_threshold;
    opts.include_schemas = parsed.schemas;
    opts.exclude_schemas = parsed.exclude_schemas;
    opts.mask_config = mask_config;
    opts.mask_config_hydrated = mask_config_hydrated;
    opts.auto_mask = !parsed.flags.contains("no-auto-mask");
    opts.salt = salt;
    opts.email_domain = parsed.values.get("email-domain").cloned();
    opts.date_shift_days = date_shift_days;
    opts.verify = !parsed.flags.contains("no-verify");
    opts.receipt_html = receipt_html;
    opts.graph = graph;
    opts.graph_hydrated = graph_hydrated;
    opts.timeout_secs = timeout_secs;

    match create_twin(&opts) {
        Ok(report) => {
            let payload: Value =
                serde_json::to_value(&report).unwrap_or_else(|_| json!({"ok": report.ok}));
            let mode = match report.mode {
                TwinMode::Stratified => "stratified",
                TwinMode::Around => "around",
            };
            let leaks = report
                .verification
                .as_ref()
                .map_or(0, |verify| verify.pii_leaks_found);
            let orphans = report
                .verification
                .as_ref()
                .map_or(0, |verify| verify.fk_orphan_edges);
            let human = format!(
                "keel twin ({mode}): ok={} | tables={} | rows={}/{} | edge_cases={} | pii_leaks={} | fk_orphan_edges={} | out={}\n",
                report.ok,
                report.tables_total,
                report.twin_rows_total,
                report.source_rows_total,
                report.edge_cases.total_edge_case_rows,
                leaks,
                orphans,
                report.output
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

fn twin_verify(args: &[OsString], format: OutputFormat) -> i32 {
    let parsed = match parse_twin_args(args) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    if parsed.flags.contains("help") {
        print_twin_help();
        return keel_core::envelope::EXIT_OK;
    }

    let base = parsed
        .values
        .get("dir")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let context = ProjectContext::discover(&base).ok().flatten();

    let (source_raw, twin_raw) = match parsed.positionals.as_slice() {
        [twin_only] => {
            let hydrated_source = parsed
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
            let Some(source) = hydrated_source else {
                return emit_error(
                    format,
                    "E_MISSING_DB",
                    "keel twin verify <TWIN.db> requires a source DB, --db, DATABASE_URL, or an initialized .keel project",
                );
            };
            (source, twin_only.clone())
        }
        [source, twin, ..] => (source.clone(), twin.clone()),
        [] => {
            return emit_error(
                format,
                "E_USAGE",
                "usage: keel twin verify [SOURCE] <TWIN.db> [--mask-config PATH]",
            );
        }
    };

    let source = resolve_db_source(&source_raw, &base, context.as_ref());
    let twin = resolve_output_spec(&twin_raw, &base);
    let timeout_secs = match parse_opt_u64(&parsed, "timeout-secs") {
        Ok(val) => val.unwrap_or(30),
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };

    let explicit_mask_path = parsed
        .values
        .get("mask-config")
        .or_else(|| parsed.values.get("config"))
        .map(|raw| resolve_input_path(raw, &base));
    let mask_config = if let Some(path) = explicit_mask_path {
        match MaskConfig::load(&path.display().to_string()) {
            Ok(cfg) => Some(cfg),
            Err(error) => return emit_error(format, "E_CONFIG", &error.to_string()),
        }
    } else if let Some(path) = context.as_ref().and_then(ProjectContext::mask_config_file) {
        match MaskConfig::load(&path.display().to_string()) {
            Ok(cfg) => Some(cfg),
            Err(error) => return emit_error(format, "E_CONFIG", &error.to_string()),
        }
    } else {
        None
    };

    let graph = context.as_ref().and_then(|ctx| ctx.graph.as_ref());
    match verify_twin(&source, &twin, mask_config.as_ref(), graph, timeout_secs) {
        Ok(report) => {
            let payload: Value =
                serde_json::to_value(&report).unwrap_or_else(|_| json!({"ok": report.ok}));
            let human = format!(
                "keel twin verify: ok={} | tables={} | pii_columns={} | pii_leaks={} | fk_edges={} | fk_orphan_edges={}\n",
                report.ok,
                report.tables_checked,
                report.pii_columns_checked,
                report.pii_leaks_found,
                report.fk_edges_checked,
                report.fk_orphan_edges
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

fn parse_twin_args(args: &[OsString]) -> Result<TwinCliArgs, String> {
    let value_keys: HashSet<&str> = [
        "out",
        "db",
        "dsn",
        "rows",
        "sample",
        "seed",
        "hops",
        "peers",
        "lookup-threshold",
        "mask-config",
        "config",
        "salt",
        "email-domain",
        "date-shift-days",
        "receipt",
        "html",
        "dir",
        "timeout-secs",
    ]
    .into_iter()
    .collect();
    let flag_keys: HashSet<&str> = [
        "no-edge-cases",
        "no-auto-mask",
        "require-salt",
        "no-verify",
        "help",
    ]
    .into_iter()
    .collect();

    let mut parsed = TwinCliArgs::default();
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
        if text == "-c" {
            let Some(val) = args.get(index + 1) else {
                return Err("missing value for -c".to_string());
            };
            parsed
                .values
                .insert("config".to_string(), val.to_string_lossy().to_string());
            index += 2;
            continue;
        }
        if let Some(raw) = text.strip_prefix("--") {
            let (key, inline) = raw
                .split_once('=')
                .map_or((raw, None), |(k, v)| (k, Some(v.to_string())));
            if key == "around" {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        let Some(next) = args.get(index + 1) else {
                            return Err("missing value for --around".to_string());
                        };
                        index += 1;
                        next.to_string_lossy().to_string()
                    }
                };
                parsed.around.push(value);
            } else if key == "schema" || key == "exclude-schema" {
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
                let parts = value
                    .split(',')
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .map(str::to_string);
                if key == "schema" {
                    parsed.schemas.extend(parts);
                } else {
                    parsed.exclude_schemas.extend(parts);
                }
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

fn resolve_db_source(raw: &str, base: &Path, context: Option<&ProjectContext>) -> String {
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

fn resolve_output_spec(raw: &str, base: &Path) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.starts_with("postgres://")
        || lower.starts_with("postgresql://")
        || lower.starts_with("pg://")
    {
        return raw.to_string();
    }
    let stripped = raw.strip_prefix("sqlite://").unwrap_or(raw);
    let path = Path::new(stripped);
    if path.is_absolute() {
        stripped.to_string()
    } else {
        base.join(path).display().to_string()
    }
}

fn parse_opt_usize(parsed: &TwinCliArgs, key: &str) -> Result<Option<usize>, String> {
    parsed
        .values
        .get(key)
        .map(|val| {
            val.parse::<usize>()
                .map_err(|_| format!("invalid integer value for --{key}"))
        })
        .transpose()
}

fn parse_opt_u64(parsed: &TwinCliArgs, key: &str) -> Result<Option<u64>, String> {
    parsed
        .values
        .get(key)
        .map(|val| {
            val.parse::<u64>()
                .map_err(|_| format!("invalid integer value for --{key}"))
        })
        .transpose()
}

fn parse_opt_i64(parsed: &TwinCliArgs, key: &str) -> Result<Option<i64>, String> {
    parsed
        .values
        .get(key)
        .map(|val| {
            val.parse::<i64>()
                .map_err(|_| format!("invalid integer value for --{key}"))
        })
        .transpose()
}

fn parse_opt_f64(parsed: &TwinCliArgs, key: &str) -> Result<Option<f64>, String> {
    parsed
        .values
        .get(key)
        .map(|val| {
            val.parse::<f64>()
                .map_err(|_| format!("invalid numeric value for --{key}"))
        })
        .transpose()
}

fn print_twin_help() {
    println!(
        "keel twin — Create or verify zero-PII, FK-intact production twin and bug-repro databases\n\n\
Usage:\n\
  keel twin [SOURCE] --out <TWIN.db> [options]\n\
  keel twin create [SOURCE] --out <TWIN.db> [options]\n\
  keel twin verify [SOURCE] <TWIN.db> [options]\n\n\
Options:\n\
  -o, --out <PATH>            Output local SQLite twin path\n\
  --db, --dsn <URL>           Source database URL (auto-hydrates from DATABASE_URL or .keel/keel.toml)\n\
  --rows <N>                  Target rows per table in stratified mode (default: 500)\n\
  --sample <PCT>              Percentage of rows per table (0 < pct <= 100)\n\
  --seed <U64>                Deterministic sampling seed (default: 42)\n\
  --no-edge-cases             Disable edge-case preservation (NULLs, extremes, rare categories)\n\
  --around <TBL.COL=VAL>      Surgical N-hop bug-repro target (repeatable)\n\
  --hops <N>                  Bidirectional FK hop radius in --around mode (default: 2)\n\
  --peers <M>                 Peer comparison rows per anchor table in --around mode (default: 5)\n\
  --lookup-threshold <N>      Keep small lookup tables intact up to N rows (default: 200)\n\
  -c, --mask-config <PATH>    Explicit mask.toml (auto-hydrates .keel/mask.toml when omitted)\n\
  --no-auto-mask              Disable automatic PII detection beyond mask.toml/graph\n\
  --salt <SECRET>             Deterministic HMAC salt (or MASKKEEL_SALT env var)\n\
  --require-salt              Fail if --salt / MASKKEEL_SALT is not explicitly set\n\
  --email-domain <DOMAIN>     Override synthetic email domain\n\
  --date-shift-days <DAYS>    Override date shift window in days\n\
  --receipt <PATH>            Write self-contained offline .keel.html compliance receipt\n\
  --no-verify                 Skip post-build zero-leak and FK-integrity verification\n\
  --dir <DIR>                 Project directory for .keel context discovery\n\
  --timeout-secs <N>          Database connection timeout in seconds (default: 30)"
    );
}
