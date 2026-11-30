use crate::builtin::emit_payload;
use crate::cmdutil::emit_error;
use crate::inspect_cmd::dialect_for_engine;
use datakeel::engine::check::Severity as ContractSeverity;
use keel_core::cli::OutputFormat;
use keel_graph::{DataGraph, GraphArtifacts, ProjectContext, discover_artifacts};
use serde::Serialize;
use serde_json::json;
use sqlkeel::analyzer::{CheckConfig, analyze_sql_str};
use sqlkeel::cli::{DialectArg, FailOnArg};
use sqlkeel::rules::Severity as SqlSeverity;
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Default)]
struct CheckArgs {
    path: Option<String>,
    dir: Option<String>,
    dialect: Option<String>,
    strict: bool,
}

#[derive(Debug, Serialize)]
struct Finding {
    category: &'static str,
    severity: &'static str,
    file: String,
    code: String,
    message: String,
    fix_hint: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtifactKind {
    Contract,
    Sql,
    Feature,
    Pipeline,
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckRunOutput {
    pub ok: bool,
    pub project_root: PathBuf,
    pub graph_grounded: bool,
    pub checked_contracts: usize,
    pub checked_sql: usize,
    pub checked_features: usize,
    pub checked_pipelines: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub findings: Vec<keel_report::ReportFinding>,
}

pub fn run_check_files(
    root: &Path,
    files: &[PathBuf],
    dialect_override: Option<&str>,
    strict: bool,
) -> Result<CheckRunOutput, String> {
    let context = ProjectContext::discover(root).map_err(|error| error.to_string())?;
    let effective_root = context
        .as_ref()
        .map(|ctx| ctx.root.clone())
        .unwrap_or_else(|| root.to_path_buf());
    let graph = context.as_ref().and_then(|ctx| ctx.graph.as_ref());
    let catalog = graph
        .map(DataGraph::to_sql_catalog)
        .unwrap_or_else(sqlkeel::schema::SchemaCatalog::default);
    let dialect = parse_dialect(dialect_override, graph)?;
    let check_cfg = CheckConfig {
        dialect,
        select: HashSet::new(),
        ignore: HashSet::new(),
        fail_on: FailOnArg::Error,
        max_diagnostics: 100,
    };

    let mut raw_findings = Vec::new();
    let mut checked_contracts = 0usize;
    let mut checked_sql = 0usize;
    let mut checked_features = 0usize;
    let mut checked_pipelines = 0usize;

    for path in files {
        if !path.is_file() {
            continue;
        }
        for kind in classify_file(path) {
            match kind {
                ArtifactKind::Contract => {
                    checked_contracts += 1;
                    check_contract(path, &mut raw_findings);
                }
                ArtifactKind::Sql => {
                    checked_sql += 1;
                    check_sql(path, graph, &catalog, &check_cfg, &mut raw_findings);
                }
                ArtifactKind::Feature => {
                    checked_features += 1;
                    check_feature(path, &mut raw_findings);
                }
                ArtifactKind::Pipeline => {
                    checked_pipelines += 1;
                    check_pipeline(path, &mut raw_findings);
                }
            }
        }
    }

    let findings: Vec<keel_report::ReportFinding> = raw_findings
        .into_iter()
        .map(|finding| keel_report::ReportFinding {
            category: finding.category.to_string(),
            severity: finding.severity.to_string(),
            file: finding.file,
            code: finding.code,
            message: finding.message,
            fix_hint: finding.fix_hint,
        })
        .collect();
    let error_count = findings
        .iter()
        .filter(|finding| finding.severity == "error")
        .count();
    let warning_count = findings
        .iter()
        .filter(|finding| finding.severity == "warn")
        .count();
    let ok = error_count == 0 && (!strict || warning_count == 0);
    Ok(CheckRunOutput {
        ok,
        project_root: effective_root,
        graph_grounded: graph.is_some(),
        checked_contracts,
        checked_sql,
        checked_features,
        checked_pipelines,
        error_count,
        warning_count,
        findings,
    })
}

pub fn run_project_check(
    root: &Path,
    dialect_override: Option<&str>,
    strict: bool,
) -> Result<CheckRunOutput, String> {
    let context = ProjectContext::discover(root).map_err(|error| error.to_string())?;
    let effective_root = context
        .as_ref()
        .map(|ctx| ctx.root.clone())
        .unwrap_or_else(|| root.to_path_buf());
    let artifacts = discover_artifacts(&effective_root);
    let mut files = Vec::new();
    files.extend(artifact_paths(&effective_root, &artifacts.contracts));
    files.extend(artifact_paths(&effective_root, &artifacts.sql_files));
    files.extend(artifact_paths(&effective_root, &artifacts.feature_specs));
    files.extend(artifact_paths(&effective_root, &artifacts.pipelines));
    run_check_files(&effective_root, &files, dialect_override, strict)
}

pub fn check_command(args: &[OsString], format: OutputFormat) -> i32 {
    let parsed = match parse_check_args(args) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    let started = Instant::now();
    let cwd = parsed
        .dir
        .as_ref()
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let target = parsed.path.as_ref().map(|path| {
        let path = PathBuf::from(path);
        if path.is_absolute() {
            path
        } else {
            cwd.join(path)
        }
    });
    let discovery_start = if parsed.dir.is_some() {
        cwd.clone()
    } else if let Some(target) = &target {
        if target.is_file() {
            target.parent().unwrap_or(cwd.as_path()).to_path_buf()
        } else {
            target.clone()
        }
    } else {
        cwd.clone()
    };
    let context = match ProjectContext::discover(&discovery_start) {
        Ok(context) => context,
        Err(error) => return emit_error(format, "E_PROJECT", &error.to_string()),
    };
    let root = context
        .as_ref()
        .map(|context| context.root.clone())
        .or_else(|| target.clone().filter(|path| path.is_dir()))
        .unwrap_or(cwd);
    let graph = context.as_ref().and_then(|context| context.graph.as_ref());
    let catalog = graph
        .map(DataGraph::to_sql_catalog)
        .unwrap_or_else(sqlkeel::schema::SchemaCatalog::default);
    let dialect = match parse_dialect(parsed.dialect.as_deref(), graph) {
        Ok(dialect) => dialect,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };

    let (artifacts, artifact_root) = match resolve_artifacts(target.as_deref(), &root) {
        Ok(artifacts) => artifacts,
        Err(error) => return emit_error(format, "E_IO", &error),
    };
    let check_cfg = CheckConfig {
        dialect,
        select: HashSet::new(),
        ignore: HashSet::new(),
        fail_on: FailOnArg::Error,
        max_diagnostics: 100,
    };
    let mut findings = Vec::new();
    let mut checked_contracts = 0usize;
    let mut checked_sql = 0usize;
    let mut checked_features = 0usize;
    let mut checked_pipelines = 0usize;

    for path in artifact_paths(&artifact_root, &artifacts.contracts) {
        checked_contracts += 1;
        check_contract(&path, &mut findings);
    }
    for path in artifact_paths(&artifact_root, &artifacts.sql_files) {
        checked_sql += 1;
        check_sql(&path, graph, &catalog, &check_cfg, &mut findings);
    }
    for path in artifact_paths(&artifact_root, &artifacts.feature_specs) {
        checked_features += 1;
        check_feature(&path, &mut findings);
    }
    for path in artifact_paths(&artifact_root, &artifacts.pipelines) {
        checked_pipelines += 1;
        check_pipeline(&path, &mut findings);
    }

    let error_count = findings
        .iter()
        .filter(|finding| finding.severity == "error")
        .count();
    let warning_count = findings
        .iter()
        .filter(|finding| finding.severity == "warn")
        .count();
    let ok = error_count == 0 && (!parsed.strict || warning_count == 0);
    let payload = json!({
        "ok": ok,
        "elapsed_ms": started.elapsed().as_millis(),
        "project_root": root.display().to_string(),
        "graph_grounded": graph.is_some(),
        "checked": {
            "contracts": checked_contracts,
            "sql_files": checked_sql,
            "feature_specs": checked_features,
            "pipelines": checked_pipelines,
        },
        "error_count": error_count,
        "warning_count": warning_count,
        "findings": findings,
    });
    let human = format!(
        "keel check: {} | errors={} warnings={} contracts={} sql={} features={} pipelines={} elapsed_ms={}\n",
        if ok { "PASS" } else { "FAIL" },
        error_count,
        warning_count,
        checked_contracts,
        checked_sql,
        checked_features,
        checked_pipelines,
        started.elapsed().as_millis()
    );
    emit_payload(&payload, format, &human, &human);
    if ok {
        keel_core::envelope::EXIT_OK
    } else {
        keel_core::envelope::EXIT_CHECK_FAILED
    }
}

fn parse_check_args(args: &[OsString]) -> Result<CheckArgs, String> {
    let mut parsed = CheckArgs::default();
    let mut index = 0;
    while index < args.len() {
        let text = args[index].to_string_lossy().to_string();
        if text == "--strict" {
            parsed.strict = true;
        } else if let Some((key, inline)) = text.strip_prefix("--").map(|raw| {
            raw.split_once('=')
                .map_or((raw, None), |(k, v)| (k, Some(v)))
        }) {
            let value = if let Some(value) = inline {
                value.to_string()
            } else {
                index += 1;
                let Some(value) = args.get(index) else {
                    return Err(format!("missing value for --{key}"));
                };
                value.to_string_lossy().to_string()
            };
            match key {
                "dir" => parsed.dir = Some(value),
                "dialect" => parsed.dialect = Some(value),
                _ => return Err(format!("unknown option --{key}")),
            }
        } else if parsed.path.is_none() {
            parsed.path = Some(text);
        } else {
            return Err("usage: keel check [PATH] [--strict] [--dialect <DIALECT>]".to_string());
        }
        index += 1;
    }
    Ok(parsed)
}

fn parse_dialect(raw: Option<&str>, graph: Option<&DataGraph>) -> Result<DialectArg, String> {
    match raw.map(|value| value.to_ascii_lowercase()) {
        None => Ok(graph
            .map(|graph| dialect_for_engine(&graph.engine))
            .unwrap_or(DialectArg::Postgres)),
        Some(value) if value == "postgres" => Ok(DialectArg::Postgres),
        Some(value) if value == "sqlite" => Ok(DialectArg::Sqlite),
        Some(value) if value == "duckdb" => Ok(DialectArg::Duckdb),
        Some(value) if value == "snowflake" => Ok(DialectArg::Snowflake),
        Some(value) if value == "bigquery" => Ok(DialectArg::Bigquery),
        Some(value) if value == "generic" => Ok(DialectArg::Generic),
        Some(value) => Err(format!("invalid --dialect value '{value}'")),
    }
}

fn resolve_artifacts(
    target: Option<&Path>,
    root: &Path,
) -> Result<(GraphArtifacts, PathBuf), String> {
    if let Some(target) = target {
        if target.is_file() {
            let mut artifacts = GraphArtifacts::default();
            let relative = target.display().to_string();
            for kind in classify_file(target) {
                match kind {
                    ArtifactKind::Contract => artifacts.contracts.push(relative.clone()),
                    ArtifactKind::Sql => artifacts.sql_files.push(relative.clone()),
                    ArtifactKind::Feature => artifacts.feature_specs.push(relative.clone()),
                    ArtifactKind::Pipeline => artifacts.pipelines.push(relative.clone()),
                }
            }
            return Ok((artifacts, root.to_path_buf()));
        }
        if target.is_dir() {
            return Ok((discover_artifacts(target), target.to_path_buf()));
        }
        return Err(format!("check target does not exist: {}", target.display()));
    }
    Ok((discover_artifacts(root), root.to_path_buf()))
}

fn artifact_paths(root: &Path, values: &[String]) -> Vec<PathBuf> {
    values
        .iter()
        .map(|value| {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                path
            } else {
                root.join(path)
            }
        })
        .collect()
}

fn classify_file(path: &Path) -> Vec<ArtifactKind> {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut kinds = Vec::new();
    if extension == "sql" {
        kinds.push(ArtifactKind::Sql);
    }
    if !matches!(extension.as_str(), "yaml" | "yml" | "toml") {
        return kinds;
    }
    let content = std::fs::read_to_string(path).unwrap_or_default();
    let in_contracts_dir = path
        .components()
        .any(|component| component.as_os_str() == "contracts");
    if file_name == "datakeel.toml"
        || file_name.ends_with(".odcs.yaml")
        || file_name.ends_with(".odcs.yml")
        || in_contracts_dir
        || (content.contains("apiVersion:") && content.contains("schema:"))
        || (content.contains("[contract]") && content.contains("[[columns]]"))
    {
        kinds.push(ArtifactKind::Contract);
    }
    if extension == "toml"
        && (file_name == "feakeel.toml"
            || file_name.ends_with(".fea.toml")
            || (content.contains("[spec]") && content.contains("[spine]")))
    {
        kinds.push(ArtifactKind::Feature);
    }
    if extension == "toml"
        && (file_name == "runkeel.toml"
            || file_name.ends_with(".pipeline.toml")
            || (content.contains("[pipeline]") && content.contains("[[steps]]")))
    {
        kinds.push(ArtifactKind::Pipeline);
    }
    kinds
}

fn check_contract(path: &Path, findings: &mut Vec<Finding>) {
    match datakeel::engine::lint::lint_contract_file(path) {
        Ok(report) => {
            for issue in report.issues {
                findings.push(Finding {
                    category: "contract",
                    severity: match issue.severity {
                        ContractSeverity::Error => "error",
                        ContractSeverity::Warning => "warn",
                    },
                    file: path.display().to_string(),
                    code: issue.code.to_string(),
                    message: issue.message,
                    fix_hint: issue.fix_hint,
                });
            }
        }
        Err(error) => findings.push(Finding {
            category: "contract",
            severity: "error",
            file: path.display().to_string(),
            code: "DK_CONTRACT_LOAD_ERROR".to_string(),
            message: error.to_string(),
            fix_hint: "Fix the contract syntax or remove it from the checked artifact set."
                .to_string(),
        }),
    }
}

fn check_sql(
    path: &Path,
    graph: Option<&DataGraph>,
    catalog: &sqlkeel::schema::SchemaCatalog,
    config: &CheckConfig,
    findings: &mut Vec<Finding>,
) {
    let sql = match std::fs::read_to_string(path) {
        Ok(sql) => sql,
        Err(error) => {
            findings.push(Finding {
                category: "sql",
                severity: "error",
                file: path.display().to_string(),
                code: "SQL_IO_ERROR".to_string(),
                message: error.to_string(),
                fix_hint: "Verify the SQL file exists and is readable.".to_string(),
            });
            return;
        }
    };
    let file = path.display().to_string();
    for diagnostic in analyze_sql_str(&file, &sql, catalog, config) {
        findings.push(Finding {
            category: "sql",
            severity: match diagnostic.severity {
                SqlSeverity::Error => "error",
                SqlSeverity::Warning => "warn",
            },
            file: file.clone(),
            code: diagnostic.code.to_string(),
            message: diagnostic.message,
            fix_hint: diagnostic.fix_hint,
        });
    }
    if let Some(graph) = graph {
        for warning in graph.check_sql_normalization_hints(&sql) {
            findings.push(Finding {
                category: "sql",
                severity: "error",
                file: file.clone(),
                code: "G001_JOIN_NORMALIZATION".to_string(),
                message: warning.message,
                fix_hint: warning.fix_hint,
            });
        }
    }
}

fn check_feature(path: &Path, findings: &mut Vec<Finding>) {
    let spec = match feakeel::spec::FeatureSpec::from_file(path) {
        Ok(spec) => spec,
        Err(error) => {
            findings.push(Finding {
                category: "feature",
                severity: "error",
                file: path.display().to_string(),
                code: "FEA_SPEC_LOAD_ERROR".to_string(),
                message: error,
                fix_hint: "Fix the feature spec TOML structure.".to_string(),
            });
            return;
        }
    };
    for finding in feakeel::spec::validate_spec(&spec).findings {
        findings.push(Finding {
            category: "feature",
            severity: match finding.severity {
                feakeel::spec::FindingSeverity::Error => "error",
                feakeel::spec::FindingSeverity::Warn => "warn",
            },
            file: path.display().to_string(),
            code: finding.code,
            message: finding.message,
            fix_hint: finding.fix_hint,
        });
    }
}

fn check_pipeline(path: &Path, findings: &mut Vec<Finding>) {
    let result = runkeel::manifest::PipelineManifest::load(path).and_then(|manifest| {
        manifest
            .select_subset(&[], None)
            .and_then(|subset| manifest.build_plan_report(&subset).map(|_| ()))
    });
    if let Err(error) = result {
        findings.push(Finding {
            category: "pipeline",
            severity: "error",
            file: path.display().to_string(),
            code: "RUN_PIPELINE_INVALID".to_string(),
            message: error.to_string(),
            fix_hint: "Fix the pipeline manifest, step dependencies, and generated commands."
                .to_string(),
        });
    }
}
