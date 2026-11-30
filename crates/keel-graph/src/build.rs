use crate::config::{ProjectConfig, graph_path};
use crate::error::GraphError;
use crate::model::{
    DataGraph, GRAPH_SCHEMA_VERSION, GraphArtifacts, GraphInferredEdge, GraphPiiColumn,
    GraphVerifyReport,
};
use chrono::Utc;
use ignore::WalkBuilder;
use mapkeel::diff::DiffOptions;
use mapkeel::discover::DiscoverOptions;
use mapkeel::introspect::IntrospectOptions;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct BuildOptions {
    pub discover_fks: bool,
    pub scan_pii: bool,
    pub include_schemas: Vec<String>,
    pub exclude_schemas: Vec<String>,
    pub include_views: bool,
    pub min_coverage: f64,
    pub sample_limit: usize,
    pub pii_sample_rows: usize,
    pub timeout_secs: u64,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            discover_fks: true,
            scan_pii: true,
            include_schemas: Vec::new(),
            exclude_schemas: Vec::new(),
            include_views: false,
            min_coverage: 60.0,
            sample_limit: 5000,
            pii_sample_rows: 1000,
            timeout_secs: 30,
        }
    }
}

impl From<&ProjectConfig> for BuildOptions {
    fn from(config: &ProjectConfig) -> Self {
        Self {
            discover_fks: config.discovery.discover_fks,
            scan_pii: config.discovery.scan_pii,
            include_schemas: config.database.include_schemas.clone(),
            exclude_schemas: config.database.exclude_schemas.clone(),
            include_views: config.database.include_views,
            min_coverage: config.discovery.min_coverage,
            sample_limit: config.discovery.sample_limit,
            pii_sample_rows: config.discovery.pii_sample_rows,
            timeout_secs: config.database.timeout_secs,
        }
    }
}

pub fn build_graph(
    db_url: &str,
    project_root: &Path,
    opts: &BuildOptions,
) -> Result<DataGraph, GraphError> {
    let mut conn = mapkeel::introspect::DbConn::open(db_url, opts.timeout_secs)
        .map_err(|error| GraphError::Map(error.to_string()))?;
    let introspect_opts = IntrospectOptions {
        include_schemas: opts.include_schemas.clone(),
        exclude_schemas: opts.exclude_schemas.clone(),
        include_views: opts.include_views,
        exact_counts: false,
    };
    let (tables, declared_fks) = conn
        .introspect(&introspect_opts)
        .map_err(|error| GraphError::Map(error.to_string()))?;
    let discovered = if opts.discover_fks {
        mapkeel::discover::discover_implicit_edges(
            &mut conn,
            &tables,
            &declared_fks,
            &DiscoverOptions {
                min_coverage: opts.min_coverage,
                sample_limit: opts.sample_limit,
                cross_schema_only: false,
            },
        )
        .map_err(|error| GraphError::Map(error.to_string()))?
    } else {
        Vec::new()
    };
    let anomalies = mapkeel::anomalies::detect_anomalies(&tables, &declared_fks, &discovered);
    let database_map = mapkeel::build_database_map(
        conn.db_name().to_string(),
        conn.engine().to_string(),
        tables,
        declared_fks,
        discovered,
        anomalies,
    );

    let scan = if opts.scan_pii {
        Some(
            maskkeel::pipeline::scan_source(db_url, &opts.include_schemas, opts.pii_sample_rows)
                .map_err(|error| GraphError::Mask(error.to_string()))?,
        )
    } else {
        None
    };
    let mut pii_columns = scan
        .map(|report| {
            report
                .findings
                .into_iter()
                .map(|finding| GraphPiiColumn {
                    table: finding.table,
                    column: finding.column,
                    pii_type: finding.pii_type,
                    strategy: finding.recommended_strategy.as_str().to_string(),
                    confidence: finding.confidence,
                    reason: finding.reason,
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let mut graph = DataGraph {
        schema_version: GRAPH_SCHEMA_VERSION,
        generated_at: Utc::now().to_rfc3339(),
        source_fingerprint: String::new(),
        database: database_map.database,
        engine: database_map.engine,
        schemas: database_map.schemas,
        tables: database_map.tables,
        declared_fks: database_map.foreign_keys,
        inferred_fks: database_map
            .inferred_edges
            .into_iter()
            .map(GraphInferredEdge::from)
            .collect(),
        pii_columns: Vec::new(),
        anomalies: database_map.anomalies,
        artifacts: discover_artifacts(project_root),
    };
    graph.pii_columns.append(&mut pii_columns);
    sort_graph(&mut graph);
    graph.source_fingerprint = fingerprint_graph(&graph, project_root)?;
    Ok(graph)
}

pub fn verify_graph(
    existing: &DataGraph,
    db_url: &str,
    project_root: &Path,
    opts: &BuildOptions,
    fail_on_breaking: bool,
    fail_on_any: bool,
) -> Result<GraphVerifyReport, GraphError> {
    let live = build_graph(db_url, project_root, opts)?;
    let baseline_map = graph_database_map(existing);
    let live_map = graph_database_map(&live);
    let effective_fail_on_breaking = fail_on_breaking || !fail_on_any;
    let diff = mapkeel::diff::diff_maps(
        &baseline_map,
        &live_map,
        &DiffOptions {
            fail_on_breaking: effective_fail_on_breaking,
            fail_on_any,
            fail_on_new_anomalies: false,
        },
    );

    let existing_pii = pii_keys(existing);
    let live_pii = pii_keys(&live);
    let new_pii_columns = live_pii
        .difference(&existing_pii)
        .cloned()
        .collect::<Vec<_>>();
    let removed_pii_columns = existing_pii
        .difference(&live_pii)
        .cloned()
        .collect::<Vec<_>>();
    let existing_edges = edge_keys(existing);
    let live_edges = edge_keys(&live);
    let new_inferred_edges = live_edges.difference(&existing_edges).count();
    let removed_inferred_edges = existing_edges.difference(&live_edges).count();
    let changed_tables = diff
        .modified_columns
        .iter()
        .map(|column| column.table.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let graph_change_count = new_pii_columns.len()
        + removed_pii_columns.len()
        + new_inferred_edges
        + removed_inferred_edges;
    let non_breaking_change_count =
        diff.total_changes.saturating_sub(diff.breaking_count) + graph_change_count;
    let total_change_count = diff.total_changes + graph_change_count;
    let ok = if fail_on_any {
        total_change_count == 0
    } else if effective_fail_on_breaking {
        diff.breaking_count == 0
    } else {
        true
    };

    Ok(GraphVerifyReport {
        ok,
        fingerprint_changed: existing.source_fingerprint != live.source_fingerprint,
        breaking_change_count: diff.breaking_count,
        non_breaking_change_count,
        added_tables: diff.added_tables.clone(),
        removed_tables: diff.removed_tables.clone(),
        changed_tables,
        new_pii_columns,
        removed_pii_columns,
        new_inferred_edges,
        removed_inferred_edges,
        diff,
    })
}

fn graph_database_map(graph: &DataGraph) -> mapkeel::model::DatabaseMap {
    mapkeel::build_database_map(
        graph.database.clone(),
        graph.engine.clone(),
        graph.tables.clone(),
        graph.declared_fks.clone(),
        graph
            .inferred_fks
            .iter()
            .map(mapkeel::model::InferredEdge::from)
            .collect(),
        graph.anomalies.clone(),
    )
}

fn fingerprint_graph(graph: &DataGraph, project_root: &Path) -> Result<String, GraphError> {
    let canonical = json!({
        "schema_version": graph.schema_version,
        "database": graph.database,
        "engine": graph.engine,
        "schemas": graph.schemas,
        "tables": graph.tables,
        "declared_fks": graph.declared_fks,
        "inferred_fks": graph.inferred_fks,
        "pii_columns": graph.pii_columns,
        "anomalies": graph.anomalies,
        "artifacts": graph.artifacts,
    });
    let bytes = serde_json::to_vec(&canonical).map_err(|error| GraphError::Json {
        path: graph_path(project_root),
        detail: error.to_string(),
    })?;
    let digest = Sha256::digest(&bytes);
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        output.push_str(&format!("{byte:02x}"));
    }
    Ok(output)
}

fn sort_graph(graph: &mut DataGraph) {
    graph
        .schemas
        .sort_by(|left, right| left.name.cmp(&right.name));
    graph
        .tables
        .sort_by(|left, right| left.qualified_name.cmp(&right.qualified_name));
    graph.declared_fks.sort_by(|left, right| {
        (
            &left.from_schema,
            &left.from_table,
            &left.from_column,
            &left.to_schema,
            &left.to_table,
            &left.to_column,
        )
            .cmp(&(
                &right.from_schema,
                &right.from_table,
                &right.from_column,
                &right.to_schema,
                &right.to_table,
                &right.to_column,
            ))
    });
    graph.inferred_fks.sort_by(|left, right| {
        (
            &left.from_schema,
            &left.from_table,
            &left.from_column,
            &left.to_schema,
            &left.to_table,
            &left.to_column,
        )
            .cmp(&(
                &right.from_schema,
                &right.from_table,
                &right.from_column,
                &right.to_schema,
                &right.to_table,
                &right.to_column,
            ))
    });
    graph
        .pii_columns
        .sort_by(|left, right| (&left.table, &left.column).cmp(&(&right.table, &right.column)));
    graph.anomalies.sort_by(|left, right| {
        (&left.table, &left.code, &left.message).cmp(&(&right.table, &right.code, &right.message))
    });
    graph.artifacts.contracts.sort();
    graph.artifacts.rules.sort();
    graph.artifacts.sql_files.sort();
    graph.artifacts.feature_specs.sort();
    graph.artifacts.pipelines.sort();
    graph.artifacts.drift_baselines.sort();
}

fn pii_keys(graph: &DataGraph) -> BTreeSet<String> {
    graph
        .pii_columns
        .iter()
        .map(|column| format!("{}.{}", column.table, column.column))
        .collect()
}

fn edge_keys(graph: &DataGraph) -> BTreeSet<String> {
    graph
        .inferred_fks
        .iter()
        .map(|edge| {
            format!(
                "{}.{}.{}>{}.{}.{}",
                edge.from_schema,
                edge.from_table,
                edge.from_column,
                edge.to_schema,
                edge.to_table,
                edge.to_column
            )
        })
        .collect()
}

pub fn discover_artifacts(project_root: &Path) -> GraphArtifacts {
    let mut artifacts = GraphArtifacts::default();
    for entry in WalkBuilder::new(project_root)
        .hidden(false)
        .build()
        .flatten()
    {
        let path = entry.path();
        if !path.is_file() || skipped_artifact_path(project_root, path) {
            continue;
        }
        let relative = path
            .strip_prefix(project_root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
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
        if extension == "sql" {
            artifacts.sql_files.push(relative.clone());
        }
        if extension == "json" && is_drift_baseline(path) {
            artifacts.drift_baselines.push(relative.clone());
        }
        if !matches!(extension.as_str(), "yaml" | "yml" | "toml") {
            continue;
        }
        let content = std::fs::read_to_string(path).unwrap_or_default();
        let in_contracts_dir = Path::new(&relative)
            .components()
            .any(|component| component.as_os_str() == "contracts");
        if file_name == "datakeel.toml"
            || file_name.ends_with(".odcs.yaml")
            || file_name.ends_with(".odcs.yml")
            || in_contracts_dir
            || (content.contains("apiVersion:") && content.contains("schema:"))
            || (content.contains("[contract]") && content.contains("[[columns]]"))
        {
            artifacts.contracts.push(relative.clone());
        }
        if relative == ".keel/rules.toml"
            || file_name == "rules.toml"
            || file_name.ends_with(".rules.toml")
            || content.contains("[[table_rules]]")
            || content.contains("[grain]")
        {
            artifacts.rules.push(relative.clone());
        }
        if extension == "toml"
            && (file_name == "feakeel.toml"
                || file_name.ends_with(".fea.toml")
                || (content.contains("[spec]") && content.contains("[spine]")))
        {
            artifacts.feature_specs.push(relative.clone());
        }
        if extension == "toml"
            && (file_name == "runkeel.toml"
                || file_name.ends_with(".pipeline.toml")
                || (content.contains("[pipeline]") && content.contains("[[steps]]")))
        {
            artifacts.pipelines.push(relative.clone());
        }
    }
    artifacts.contracts.sort();
    artifacts.rules.sort();
    artifacts.sql_files.sort();
    artifacts.feature_specs.sort();
    artifacts.pipelines.sort();
    artifacts.drift_baselines.sort();
    artifacts
}

fn skipped_artifact_path(project_root: &Path, path: &Path) -> bool {
    let relative = path.strip_prefix(project_root).unwrap_or(path);
    if relative == Path::new(".keel/rules.toml") {
        return false;
    }
    relative.components().any(|component| {
        matches!(
            component.as_os_str().to_str(),
            Some(".git" | ".keel" | "target" | "node_modules" | "tmp" | ".venv" | "__pycache__")
        )
    })
}

fn is_drift_baseline(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if metadata.len() > 5 * 1024 * 1024 {
        return false;
    }
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(&raw)
        .ok()
        .and_then(|value| {
            value
                .get("tool")
                .and_then(|tool| tool.as_str())
                .map(str::to_string)
        })
        .is_some_and(|tool| tool == "driftkeel")
}
