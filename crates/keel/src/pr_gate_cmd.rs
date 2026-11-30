use crate::builtin::emit_payload;
use crate::check_cmd::{run_check_files, run_project_check};
use crate::cmdutil::{emit_error, resolve_input_path};
use crate::fuzz_cmd::resolve_db_url;
use chrono::Utc;
use keel_core::cli::OutputFormat;
use keel_fuzz::{FuzzOptions, FuzzSeverity, fuzz_query};
use keel_graph::{BuildOptions, ProjectContext, verify_graph};
use keel_report::{
    GateResult, KeelReportBundle, PrGateReport, REPORT_SCHEMA_VERSION, ReportFinding, ReportKpi,
    ReportSection, render_bundle_html, render_pr_comment_md,
};
use serde_json::{Value, json};
use statkeel::audit::{AuditOptions, FindingSeverity, audit_query};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Default)]
struct PrGateArgs {
    values: HashMap<String, String>,
    files: Vec<String>,
    flags: HashSet<String>,
}

pub fn pr_gate_command(args: &[OsString], format: OutputFormat) -> i32 {
    if args
        .first()
        .is_some_and(|first| matches!(first.to_string_lossy().as_ref(), "--help" | "-h"))
    {
        print_pr_gate_help();
        return keel_core::envelope::EXIT_OK;
    }

    let parsed = match parse_pr_gate_args(args) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    if parsed.flags.contains("help") {
        print_pr_gate_help();
        return keel_core::envelope::EXIT_OK;
    }

    let base_dir = parsed
        .values
        .get("dir")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let context = ProjectContext::discover(&base_dir).ok().flatten();
    let root = context
        .as_ref()
        .map(|ctx| ctx.root.clone())
        .unwrap_or_else(|| base_dir.clone());
    let strict = parsed.flags.contains("strict");
    let base_ref = parsed.values.get("base").cloned();
    let scan_all = parsed.flags.contains("all");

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
        .map(|raw| resolve_db_url(&raw, &base_dir, context.as_ref()));

    let target_files = if !parsed.files.is_empty() {
        Some(
            parsed
                .files
                .iter()
                .map(|file| resolve_input_path(file, &base_dir))
                .collect::<Vec<_>>(),
        )
    } else if !scan_all {
        detect_git_changed_files(&root, base_ref.as_deref())
    } else {
        None
    };

    let changed_display: Vec<String> = target_files
        .as_ref()
        .map(|paths| {
            paths
                .iter()
                .map(|p| {
                    p.strip_prefix(&root)
                        .unwrap_or(p.as_path())
                        .display()
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();

    let mut gates = Vec::new();
    let mut findings = Vec::new();

    let check_res = match &target_files {
        Some(files) if !files.is_empty() => run_check_files(&root, files, None, strict),
        _ => run_project_check(&root, None, strict),
    };
    let check = match check_res {
        Ok(res) => res,
        Err(error) => return emit_error(format, "E_PROJECT", &error),
    };
    let checked_total = check.checked_contracts
        + check.checked_sql
        + check.checked_features
        + check.checked_pipelines;
    gates.push(GateResult {
        name: "check".to_string(),
        ok: check.ok,
        verdict: if check.ok { "PASS" } else { "FAIL" }.to_string(),
        checked_count: checked_total,
        error_count: check.error_count,
        warning_count: check.warning_count,
        summary: format!(
            "contracts={} sql={} features={} pipelines={} graph_grounded={}",
            check.checked_contracts,
            check.checked_sql,
            check.checked_features,
            check.checked_pipelines,
            check.graph_grounded
        ),
    });
    findings.extend(check.findings);

    if parsed.flags.contains("verify-graph") {
        let Some(existing_graph) = context.as_ref().and_then(|ctx| ctx.graph.as_ref()) else {
            return emit_error(
                format,
                "E_GRAPH",
                "--verify-graph requires an initialized .keel/graph.json",
            );
        };
        let Some(db) = db_url.as_deref() else {
            return emit_error(
                format,
                "E_MISSING_DB",
                "--verify-graph requires --db, DATABASE_URL, or .keel/keel.toml",
            );
        };
        let build_opts = context
            .as_ref()
            .and_then(|ctx| ctx.config.as_ref())
            .map(BuildOptions::from)
            .unwrap_or_default();
        match verify_graph(existing_graph, db, &root, &build_opts, true, strict) {
            Ok(v) => {
                let err_cnt = v.breaking_change_count;
                let warn_cnt = v.non_breaking_change_count;
                if !v.ok {
                    findings.push(ReportFinding {
                        category: "graph".to_string(),
                        severity: "error".to_string(),
                        file: ".keel/graph.json".to_string(),
                        code: "GRAPH_DRIFT".to_string(),
                        message: format!(
                            "Schema drift detected: {} breaking, {} non-breaking changes",
                            err_cnt, warn_cnt
                        ),
                        fix_hint: "Run `keel graph refresh` after reviewing schema changes."
                            .to_string(),
                    });
                }
                gates.push(GateResult {
                    name: "graph_verify".to_string(),
                    ok: v.ok,
                    verdict: if v.ok { "PASS" } else { "FAIL" }.to_string(),
                    checked_count: 1,
                    error_count: err_cnt,
                    warning_count: warn_cnt,
                    summary: format!(
                        "breaking={} non_breaking={} new_pii={}",
                        err_cnt,
                        warn_cnt,
                        v.new_pii_columns.len()
                    ),
                });
            }
            Err(error) => return emit_error(format, "E_GRAPH", &error.to_string()),
        }
    }

    let sql_targets = collect_sql_targets(&root, target_files.as_deref());
    let run_audit = parsed.flags.contains("audit-changed")
        || (!parsed.flags.contains("no-audit") && db_url.is_some() && !sql_targets.is_empty());
    if run_audit && let Some(db) = db_url.as_deref() {
        let rules_path = context
            .as_ref()
            .and_then(ProjectContext::rules_file)
            .map(|p| p.display().to_string());
        let mut audit_errors = 0usize;
        let mut audit_warnings = 0usize;
        for sql_path in &sql_targets {
            let Ok(sql) = std::fs::read_to_string(sql_path) else {
                continue;
            };
            let rel = sql_path
                .strip_prefix(&root)
                .unwrap_or(sql_path.as_path())
                .display()
                .to_string();
            let opts = AuditOptions {
                db: Some(db.to_string()),
                rules_path: rules_path.clone(),
                max_fanout: 1.05,
                max_drop_pct: 50.0,
                samples: 5,
                timeout_secs: 30,
                strict,
                assertions: Vec::new(),
                trace_key: None,
            };
            match audit_query(&sql, &opts) {
                Ok(report) => {
                    audit_errors += report.high_count;
                    audit_warnings += report.medium_count;
                    for finding in report.findings {
                        findings.push(ReportFinding {
                            category: format!("audit:{}", finding.category),
                            severity: match finding.severity {
                                FindingSeverity::High => "error",
                                FindingSeverity::Medium => "warn",
                                FindingSeverity::Info => "info",
                            }
                            .to_string(),
                            file: rel.clone(),
                            code: finding.code,
                            message: finding.message,
                            fix_hint: finding.fix_hint,
                        });
                    }
                }
                Err(error) => {
                    audit_errors += 1;
                    findings.push(ReportFinding {
                        category: "audit".to_string(),
                        severity: "error".to_string(),
                        file: rel,
                        code: "AUDIT_ERROR".to_string(),
                        message: error.to_string(),
                        fix_hint: "Verify SQL syntax and database connectivity.".to_string(),
                    });
                }
            }
        }
        let gate_ok = audit_errors == 0 && (!strict || audit_warnings == 0);
        gates.push(GateResult {
            name: "sql_audit".to_string(),
            ok: gate_ok,
            verdict: if gate_ok { "PASS" } else { "FAIL" }.to_string(),
            checked_count: sql_targets.len(),
            error_count: audit_errors,
            warning_count: audit_warnings,
            summary: format!(
                "audited {} SQL file(s); high={} medium={}",
                sql_targets.len(),
                audit_errors,
                audit_warnings
            ),
        });
    }

    if parsed.flags.contains("fuzz-changed") && !sql_targets.is_empty() {
        let Some(db) = db_url.as_deref() else {
            return emit_error(
                format,
                "E_MISSING_DB",
                "--fuzz-changed requires --db, DATABASE_URL, or an initialized .keel project",
            );
        };
        let mut fuzz_errors = 0usize;
        let mut fuzz_warnings = 0usize;
        for sql_path in &sql_targets {
            let Ok(sql) = std::fs::read_to_string(sql_path) else {
                continue;
            };
            let rel = sql_path
                .strip_prefix(&root)
                .unwrap_or(sql_path.as_path())
                .display()
                .to_string();
            let mut opts = FuzzOptions::new(db, sql);
            opts.query_label = rel.clone();
            opts.strict = strict;
            match fuzz_query(&opts) {
                Ok(report) => {
                    fuzz_errors += report.high_count;
                    fuzz_warnings += report.medium_count;
                    for finding in report.findings {
                        findings.push(ReportFinding {
                            category: format!("fuzz:{}", finding.mutation.as_str()),
                            severity: match finding.severity {
                                FuzzSeverity::High => "error",
                                FuzzSeverity::Medium => "warn",
                                FuzzSeverity::Info => "info",
                            }
                            .to_string(),
                            file: rel.clone(),
                            code: finding.code,
                            message: finding.message,
                            fix_hint: finding.fix_hint,
                        });
                    }
                }
                Err(error) => {
                    fuzz_errors += 1;
                    findings.push(ReportFinding {
                        category: "fuzz".to_string(),
                        severity: "error".to_string(),
                        file: rel,
                        code: error.code().to_string(),
                        message: error.to_string(),
                        fix_hint: "Ensure the file contains a single read-only SELECT query."
                            .to_string(),
                    });
                }
            }
        }
        let gate_ok = fuzz_errors == 0 && (!strict || fuzz_warnings == 0);
        gates.push(GateResult {
            name: "sql_fuzz".to_string(),
            ok: gate_ok,
            verdict: if gate_ok { "PASS" } else { "FAIL" }.to_string(),
            checked_count: sql_targets.len(),
            error_count: fuzz_errors,
            warning_count: fuzz_warnings,
            summary: format!(
                "fuzzed {} SQL file(s); high={} medium={}",
                sql_targets.len(),
                fuzz_errors,
                fuzz_warnings
            ),
        });
    }

    let error_count: usize = gates.iter().map(|gate| gate.error_count).sum();
    let warning_count: usize = gates.iter().map(|gate| gate.warning_count).sum();
    let ok = gates.iter().all(|gate| gate.ok);
    let verdict = if ok { "PASS" } else { "FAIL" }.to_string();

    let report_path = parsed
        .values
        .get("report")
        .map(|raw| resolve_input_path(raw, &base_dir));
    let comment_path = parsed
        .values
        .get("github-comment")
        .map(|raw| resolve_input_path(raw, &base_dir));

    let pr_report = PrGateReport {
        ok,
        verdict: verdict.clone(),
        created_at: Utc::now().to_rfc3339(),
        base_ref,
        project_root: root.display().to_string(),
        changed_files: changed_display,
        gates: gates.clone(),
        error_count,
        warning_count,
        findings: findings.clone(),
        report_path: report_path.as_ref().map(|p| p.display().to_string()),
        comment_path: comment_path.as_ref().map(|p| p.display().to_string()),
    };

    let md = render_pr_comment_md(&pr_report);
    if let Some(path) = &comment_path {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(error) = std::fs::create_dir_all(parent)
        {
            return emit_error(
                format,
                "E_IO",
                &format!("failed creating {}: {error}", parent.display()),
            );
        }
        if let Err(error) = std::fs::write(path, &md) {
            return emit_error(
                format,
                "E_IO",
                &format!("failed writing {}: {error}", path.display()),
            );
        }
    }

    if let Some(path) = &report_path {
        let bundle = KeelReportBundle {
            schema_version: REPORT_SCHEMA_VERSION,
            title: "Keel PR Gate Report".to_string(),
            created_at: pr_report.created_at.clone(),
            ok,
            verdict: verdict.clone(),
            project_root: pr_report.project_root.clone(),
            kpis: vec![
                ReportKpi {
                    label: "Gates".to_string(),
                    value: gates.len().to_string(),
                    tone: if ok { "ok" } else { "bad" }.to_string(),
                },
                ReportKpi {
                    label: "Errors".to_string(),
                    value: error_count.to_string(),
                    tone: if error_count == 0 { "ok" } else { "bad" }.to_string(),
                },
                ReportKpi {
                    label: "Warnings".to_string(),
                    value: warning_count.to_string(),
                    tone: if warning_count == 0 { "ok" } else { "warn" }.to_string(),
                },
            ],
            sections: vec![ReportSection {
                id: "pr-gate".to_string(),
                title: "PR Gate Findings".to_string(),
                summary: format!(
                    "{} gates executed across {} changed files",
                    gates.len(),
                    pr_report.changed_files.len()
                ),
                kpis: Vec::new(),
                findings,
                raw_json: serde_json::to_value(&pr_report).ok(),
            }],
        };
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(error) = std::fs::create_dir_all(parent)
        {
            return emit_error(
                format,
                "E_IO",
                &format!("failed creating {}: {error}", parent.display()),
            );
        }
        if let Err(error) = std::fs::write(path, render_bundle_html(&bundle)) {
            return emit_error(
                format,
                "E_IO",
                &format!("failed writing {}: {error}", path.display()),
            );
        }
    }

    let payload: Value =
        serde_json::to_value(&pr_report).unwrap_or_else(|_| json!({"ok": pr_report.ok}));
    let human = format!(
        "keel pr-gate: {} | gates={} changed_files={} errors={} warnings={}\n",
        verdict,
        gates.len(),
        pr_report.changed_files.len(),
        error_count,
        warning_count
    );
    emit_payload(&payload, format, &human, &md);
    if ok {
        keel_core::envelope::EXIT_OK
    } else {
        keel_core::envelope::EXIT_CHECK_FAILED
    }
}

fn detect_git_changed_files(root: &Path, base_ref: Option<&str>) -> Option<Vec<PathBuf>> {
    let mut files = BTreeSet::new();
    let in_git = Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .ok()
        .is_some_and(|out| out.status.success());
    if !in_git {
        return None;
    }

    if let Some(base) = base_ref {
        let range = format!("{base}...HEAD");
        if let Ok(out) = Command::new("git")
            .current_dir(root)
            .args(["diff", "--name-only", "--diff-filter=ACMR", &range])
            .output()
            && out.status.success()
        {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    files.insert(root.join(trimmed));
                }
            }
        }
    }

    if let Ok(out) = Command::new("git")
        .current_dir(root)
        .args(["status", "--porcelain"])
        .output()
        && out.status.success()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if line.len() > 3 {
                let raw = line[3..].trim();
                let path_part = raw.rsplit_once(" -> ").map_or(raw, |(_, dst)| dst);
                let trimmed = path_part.trim_matches('"');
                if !trimmed.is_empty() {
                    files.insert(root.join(trimmed));
                }
            }
        }
    }

    if files.is_empty() {
        None
    } else {
        Some(files.into_iter().filter(|p| p.is_file()).collect())
    }
}

fn collect_sql_targets(root: &Path, changed: Option<&[PathBuf]>) -> Vec<PathBuf> {
    if let Some(files) = changed {
        return files
            .iter()
            .filter(|path| {
                path.is_file()
                    && path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
            })
            .cloned()
            .collect();
    }
    let artifacts = keel_graph::discover_artifacts(root);
    artifacts
        .sql_files
        .into_iter()
        .map(|rel| root.join(rel))
        .filter(|p| p.is_file())
        .collect()
}

fn parse_pr_gate_args(args: &[OsString]) -> Result<PrGateArgs, String> {
    let value_keys: HashSet<&str> = ["base", "dir", "db", "dsn", "report", "github-comment"]
        .into_iter()
        .collect();
    let flag_keys: HashSet<&str> = [
        "strict",
        "all",
        "verify-graph",
        "audit-changed",
        "no-audit",
        "fuzz-changed",
        "help",
    ]
    .into_iter()
    .collect();

    let mut parsed = PrGateArgs::default();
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
            if key == "files" {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        let Some(next) = args.get(index + 1) else {
                            return Err("missing value for --files".to_string());
                        };
                        index += 1;
                        next.to_string_lossy().to_string()
                    }
                };
                parsed.files.extend(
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
            parsed.files.push(text);
        }
        index += 1;
    }
    Ok(parsed)
}

fn print_pr_gate_help() {
    println!(
        "keel pr-gate — Single-command CI & pull request quality gate\n\n\
Usage:\n\
  keel pr-gate [options]\n\n\
Options:\n\
  --base <REF>              Git base ref to diff against (e.g. main)\n\
  --files <CSV>             Explicit comma-separated files to gate\n\
  --all                     Gate all project artifacts instead of only git-changed files\n\
  --strict                  Fail on warnings/medium findings as well as errors/high\n\
  --verify-graph            Verify live DB schema against .keel/graph.json\n\
  --audit-changed           Run live SQL audit on changed .sql files (auto-enabled when DB configured)\n\
  --no-audit                Skip live SQL audit gate\n\
  --fuzz-changed            Run adversarial SQL fuzzing on changed .sql files\n\
  --report <FILE.keel.html> Write self-contained offline .keel.html CI artifact\n\
  --github-comment <PATH>   Write GitHub PR comment Markdown summary\n\
  --db, --dsn <URL>         Database URL override\n\
  --dir <DIR>               Project directory for .keel context discovery"
    );
}
