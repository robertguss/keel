use crate::builtin::emit_payload;
use crate::check_cmd::run_project_check;
use crate::cmdutil::{emit_error, resolve_input_path};
use crate::fuzz_cmd::resolve_db_url;
use chrono::Utc;
use keel_core::cli::OutputFormat;
use keel_fuzz::{FuzzOptions, FuzzSeverity, fuzz_query};
use keel_graph::ProjectContext;
use keel_report::{
    KeelReportBundle, REPORT_SCHEMA_VERSION, ReportFinding, ReportKpi, ReportSection,
    render_bundle_html,
};
use serde_json::{Value, json};
use statkeel::audit::{AuditOptions, FindingSeverity, audit_query};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug, Default)]
struct ReportCliArgs {
    values: HashMap<String, String>,
    audits: Vec<String>,
    fuzzes: Vec<String>,
    inputs: Vec<String>,
    flags: HashSet<String>,
}

pub fn report_command(args: &[OsString], format: OutputFormat) -> i32 {
    if args
        .first()
        .is_some_and(|first| matches!(first.to_string_lossy().as_ref(), "--help" | "-h"))
    {
        print_report_help();
        return keel_core::envelope::EXIT_OK;
    }

    let parsed = match parse_report_args(args) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    if parsed.flags.contains("help") {
        print_report_help();
        return keel_core::envelope::EXIT_OK;
    }

    let base = parsed
        .values
        .get("dir")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let out_raw = parsed
        .values
        .get("out")
        .cloned()
        .unwrap_or_else(|| "keel-report.keel.html".to_string());
    let out_path = resolve_input_path(&out_raw, &base);
    let title = parsed
        .values
        .get("title")
        .cloned()
        .unwrap_or_else(|| "Keel Project Quality & Trust Dossier".to_string());
    let strict = parsed.flags.contains("strict");

    let context = ProjectContext::discover(&base).ok().flatten();
    let root = context
        .as_ref()
        .map(|ctx| ctx.root.clone())
        .unwrap_or_else(|| base.clone());
    let db_url = parsed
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
        })
        .map(|raw| resolve_db_url(&raw, &base, context.as_ref()));

    let mut sections = Vec::new();
    let mut total_errors = 0usize;
    let mut total_warnings = 0usize;

    if let Some(graph) = context.as_ref().and_then(|ctx| ctx.graph.as_ref()) {
        let anomaly_findings: Vec<ReportFinding> = graph
            .anomalies
            .iter()
            .map(|anomaly| ReportFinding {
                category: "schema".to_string(),
                severity: format!("{:?}", anomaly.severity).to_ascii_lowercase(),
                file: anomaly.table.clone(),
                code: anomaly.code.clone(),
                message: anomaly.message.clone(),
                fix_hint: "Inspect schema with `keel inspect` or `keel map`.".to_string(),
            })
            .collect();
        sections.push(ReportSection {
            id: "graph".to_string(),
            title: "Project Data Graph".to_string(),
            summary: format!(
                "Database `{}` ({}) | {} tables | {} declared FKs | {} inferred FKs | {} PII columns",
                graph.database,
                graph.engine,
                graph.tables.len(),
                graph.declared_fks.len(),
                graph.inferred_fks.len(),
                graph.pii_columns.len()
            ),
            kpis: vec![
                ReportKpi {
                    label: "Tables".to_string(),
                    value: graph.tables.len().to_string(),
                    tone: "neutral".to_string(),
                },
                ReportKpi {
                    label: "Declared FKs".to_string(),
                    value: graph.declared_fks.len().to_string(),
                    tone: "ok".to_string(),
                },
                ReportKpi {
                    label: "Inferred FKs".to_string(),
                    value: graph.inferred_fks.len().to_string(),
                    tone: "ok".to_string(),
                },
                ReportKpi {
                    label: "PII Columns".to_string(),
                    value: graph.pii_columns.len().to_string(),
                    tone: if graph.pii_columns.is_empty() {
                        "ok"
                    } else {
                        "warn"
                    }
                    .to_string(),
                },
            ],
            findings: anomaly_findings,
            raw_json: None,
        });
    }

    match run_project_check(&root, None, strict) {
        Ok(check) => {
            total_errors += check.error_count;
            total_warnings += check.warning_count;
            sections.push(ReportSection {
                id: "check".to_string(),
                title: "Offline Project Check".to_string(),
                summary: format!(
                    "Checked {} contracts, {} SQL files, {} feature specs, {} pipelines (graph_grounded={})",
                    check.checked_contracts,
                    check.checked_sql,
                    check.checked_features,
                    check.checked_pipelines,
                    check.graph_grounded
                ),
                kpis: vec![
                    ReportKpi {
                        label: "Errors".to_string(),
                        value: check.error_count.to_string(),
                        tone: if check.error_count == 0 { "ok" } else { "bad" }.to_string(),
                    },
                    ReportKpi {
                        label: "Warnings".to_string(),
                        value: check.warning_count.to_string(),
                        tone: if check.warning_count == 0 {
                            "ok"
                        } else {
                            "warn"
                        }
                        .to_string(),
                    },
                ],
                findings: check.findings,
                raw_json: None,
            });
        }
        Err(error) => return emit_error(format, "E_PROJECT", &error),
    }

    for (idx, audit_arg) in parsed.audits.iter().enumerate() {
        let path = resolve_input_path(audit_arg, &base);
        let sql = match std::fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) => {
                return emit_error(
                    format,
                    "E_IO",
                    &format!("failed reading {}: {error}", path.display()),
                );
            }
        };
        let rules_path = context
            .as_ref()
            .and_then(ProjectContext::rules_file)
            .map(|p| p.display().to_string());
        let opts = AuditOptions {
            db: db_url.clone(),
            rules_path,
            max_fanout: 1.05,
            max_drop_pct: 50.0,
            samples: 5,
            timeout_secs: 30,
            strict,
            assertions: Vec::new(),
            trace_key: None,
        };
        match audit_query(&sql, &opts) {
            Ok(audit) => {
                total_errors += audit.high_count;
                total_warnings += audit.medium_count;
                let findings = audit
                    .findings
                    .iter()
                    .map(|f| ReportFinding {
                        category: format!("audit:{}", f.category),
                        severity: match f.severity {
                            FindingSeverity::High => "high",
                            FindingSeverity::Medium => "medium",
                            FindingSeverity::Info => "info",
                        }
                        .to_string(),
                        file: audit_arg.clone(),
                        code: f.code.clone(),
                        message: f.message.clone(),
                        fix_hint: f.fix_hint.clone(),
                    })
                    .collect();
                sections.push(ReportSection {
                    id: format!("audit-{idx}"),
                    title: format!("SQL Audit: {audit_arg}"),
                    summary: format!(
                        "Verdict: {} | mode={} | waterfall_steps={}",
                        audit.verdict,
                        audit.mode,
                        audit.waterfall.len()
                    ),
                    kpis: vec![
                        ReportKpi {
                            label: "Verdict".to_string(),
                            value: audit.verdict.clone(),
                            tone: if audit.ok { "ok" } else { "bad" }.to_string(),
                        },
                        ReportKpi {
                            label: "High".to_string(),
                            value: audit.high_count.to_string(),
                            tone: if audit.high_count == 0 { "ok" } else { "bad" }.to_string(),
                        },
                    ],
                    findings,
                    raw_json: serde_json::to_value(&audit).ok(),
                });
            }
            Err(error) => return emit_error(format, "E_AUDIT", &error.to_string()),
        }
    }

    for (idx, fuzz_arg) in parsed.fuzzes.iter().enumerate() {
        let Some(db) = db_url.as_deref() else {
            return emit_error(
                format,
                "E_MISSING_DB",
                "keel report --fuzz requires --db, DATABASE_URL, or an initialized .keel project",
            );
        };
        let path = resolve_input_path(fuzz_arg, &base);
        let sql = match std::fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) => {
                return emit_error(
                    format,
                    "E_IO",
                    &format!("failed reading {}: {error}", path.display()),
                );
            }
        };
        let mut opts = FuzzOptions::new(db, sql);
        opts.query_label = fuzz_arg.clone();
        opts.strict = strict;
        match fuzz_query(&opts) {
            Ok(fuzz) => {
                total_errors += fuzz.high_count;
                total_warnings += fuzz.medium_count;
                let findings = fuzz
                    .findings
                    .iter()
                    .map(|f| ReportFinding {
                        category: format!("fuzz:{}", f.mutation.as_str()),
                        severity: match f.severity {
                            FuzzSeverity::High => "high",
                            FuzzSeverity::Medium => "medium",
                            FuzzSeverity::Info => "info",
                        }
                        .to_string(),
                        file: fuzz_arg.clone(),
                        code: f.code.clone(),
                        message: f.message.clone(),
                        fix_hint: f.fix_hint.clone(),
                    })
                    .collect();
                sections.push(ReportSection {
                    id: format!("fuzz-{idx}"),
                    title: format!("SQL Fuzz: {fuzz_arg}"),
                    summary: format!(
                        "Verdict: {} | scenarios={} | baseline_rows={}",
                        fuzz.verdict, fuzz.scenarios_run, fuzz.baseline.row_count
                    ),
                    kpis: vec![
                        ReportKpi {
                            label: "Verdict".to_string(),
                            value: fuzz.verdict.clone(),
                            tone: if fuzz.ok { "ok" } else { "bad" }.to_string(),
                        },
                        ReportKpi {
                            label: "Scenarios".to_string(),
                            value: fuzz.scenarios_run.to_string(),
                            tone: "neutral".to_string(),
                        },
                    ],
                    findings,
                    raw_json: serde_json::to_value(&fuzz).ok(),
                });
            }
            Err(error) => return emit_error(format, error.code(), &error.to_string()),
        }
    }

    for (idx, input_arg) in parsed.inputs.iter().enumerate() {
        let path = resolve_input_path(input_arg, &base);
        let raw = match std::fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) => {
                return emit_error(
                    format,
                    "E_IO",
                    &format!("failed reading {}: {error}", path.display()),
                );
            }
        };
        let value = extract_embedded_or_json(&raw);
        let Some(val) = value else {
            return emit_error(
                format,
                "E_PARSE",
                &format!(
                    "input `{}` is neither valid JSON nor a .keel.html receipt",
                    path.display()
                ),
            );
        };
        let ok_flag = val.get("ok").and_then(Value::as_bool).unwrap_or(true);
        if !ok_flag {
            total_errors += 1;
        }
        sections.push(ReportSection {
            id: format!("artifact-{idx}"),
            title: format!("Embedded Receipt: {input_arg}"),
            summary: format!("Artifact status: ok={ok_flag}"),
            kpis: vec![ReportKpi {
                label: "Status".to_string(),
                value: if ok_flag { "PASS" } else { "FAIL" }.to_string(),
                tone: if ok_flag { "ok" } else { "bad" }.to_string(),
            }],
            findings: Vec::new(),
            raw_json: Some(val),
        });
    }

    let ok = total_errors == 0 && (!strict || total_warnings == 0);
    let verdict = if total_errors > 0 {
        "FAIL"
    } else if total_warnings > 0 {
        "WARN"
    } else {
        "PASS"
    }
    .to_string();

    let bundle = KeelReportBundle {
        schema_version: REPORT_SCHEMA_VERSION,
        title,
        created_at: Utc::now().to_rfc3339(),
        ok,
        verdict: verdict.clone(),
        project_root: root.display().to_string(),
        kpis: vec![
            ReportKpi {
                label: "Sections".to_string(),
                value: sections.len().to_string(),
                tone: "neutral".to_string(),
            },
            ReportKpi {
                label: "Errors / High".to_string(),
                value: total_errors.to_string(),
                tone: if total_errors == 0 { "ok" } else { "bad" }.to_string(),
            },
            ReportKpi {
                label: "Warnings / Medium".to_string(),
                value: total_warnings.to_string(),
                tone: if total_warnings == 0 { "ok" } else { "warn" }.to_string(),
            },
        ],
        sections,
    };

    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        return emit_error(
            format,
            "E_IO",
            &format!("failed creating {}: {error}", parent.display()),
        );
    }
    let html = render_bundle_html(&bundle);
    if let Err(error) = std::fs::write(&out_path, &html) {
        return emit_error(
            format,
            "E_IO",
            &format!("failed writing {}: {error}", out_path.display()),
        );
    }

    let payload = json!({
        "ok": ok,
        "verdict": verdict,
        "output": out_path.display().to_string(),
        "bytes": html.len(),
        "sections": bundle.sections.len(),
        "error_count": total_errors,
        "warning_count": total_warnings,
    });
    let human = format!(
        "keel report: {} | output={} | sections={} | errors={} warnings={}\n",
        verdict,
        out_path.display(),
        bundle.sections.len(),
        total_errors,
        total_warnings
    );
    emit_payload(&payload, format, &human, &human);
    keel_core::envelope::EXIT_OK
}

fn extract_embedded_or_json(raw: &str) -> Option<Value> {
    if let Ok(parsed) = serde_json::from_str::<Value>(raw) {
        return Some(parsed);
    }
    let open = "<script type=\"application/keel-receipt+json\">";
    let close = "</script>";
    let start = raw.find(open)? + open.len();
    let end = raw[start..].find(close)? + start;
    serde_json::from_str(raw[start..end].trim()).ok()
}

fn parse_report_args(args: &[OsString]) -> Result<ReportCliArgs, String> {
    let value_keys: HashSet<&str> = ["out", "title", "dir", "db", "dsn"].into_iter().collect();
    let flag_keys: HashSet<&str> = ["strict", "help"].into_iter().collect();

    let mut parsed = ReportCliArgs::default();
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
        if let Some(raw) = text.strip_prefix("--") {
            let (key, inline) = raw
                .split_once('=')
                .map_or((raw, None), |(k, v)| (k, Some(v.to_string())));
            if matches!(key, "audit" | "fuzz" | "input") {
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
                match key {
                    "audit" => parsed.audits.push(value),
                    "fuzz" => parsed.fuzzes.push(value),
                    _ => parsed.inputs.push(value),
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
        } else if !parsed.values.contains_key("out") {
            parsed.values.insert("out".to_string(), text);
        } else {
            return Err(format!("unexpected positional argument `{text}`"));
        }
        index += 1;
    }
    Ok(parsed)
}

fn print_report_help() {
    println!(
        "keel report — Generate a self-contained offline .keel.html project dossier\n\n\
Usage:\n\
  keel report [--out FILE.keel.html] [options]\n\n\
Options:\n\
  -o, --out <PATH>     Output .keel.html report path (default: keel-report.keel.html)\n\
  --title <TEXT>       Report title\n\
  --audit <FILE.sql>   Include a live SQL audit section (repeatable)\n\
  --fuzz <FILE.sql>    Include an adversarial SQL fuzz section (repeatable)\n\
  --input <PATH>       Embed an existing JSON or .keel.html receipt (repeatable)\n\
  --db, --dsn <URL>    Database URL override\n\
  --strict             Treat warnings as failures in report verdict\n\
  --dir <DIR>          Project directory for .keel context discovery"
    );
}
