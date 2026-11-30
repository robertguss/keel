use crate::error::TwinError;
use crate::graph_rel::{RelEdge, build_edges};
use crate::mask_plan::MaskPlan;
use crate::model::{OrphanEdgeCheck, TwinLeakDetail, TwinVerifyReport};
use crate::source::{LoadedDatabase, load_source_database, load_sqlite_database, normalize_key};
use chrono::Utc;
use keel_graph::{BuildOptions, DataGraph, build_graph};
use maskkeel::config::MaskConfig;
use maskkeel::engine::{MaskStrategy, extract_embedded_pii_tokens};
use std::collections::HashSet;

pub fn verify_twin_databases(
    source_db: &LoadedDatabase,
    twin_db: &LoadedDatabase,
    edges: &[RelEdge],
    mask_plan: &MaskPlan,
) -> TwinVerifyReport {
    let mut leaks = Vec::new();
    let mut notes = Vec::new();
    let mut pii_columns_checked = 0usize;

    for (table_name, src_table) in &source_db.tables {
        let Some(twin_table) = twin_db.tables.get(table_name) else {
            notes.push(format!("table `{table_name}` missing from twin database"));
            continue;
        };

        for (col_idx, col) in src_table.schema.columns.iter().enumerate() {
            let strategy = mask_plan.strategy_for(table_name, &col.name);
            if strategy == MaskStrategy::Keep {
                continue;
            }
            let Some(twin_col_idx) = twin_table.column_index(&col.name) else {
                continue;
            };
            pii_columns_checked += 1;

            let orig_vals: HashSet<String> = src_table
                .rows
                .iter()
                .filter_map(|row| row.get(col_idx)?.as_display_string())
                .map(|val| val.trim().to_string())
                .filter(|val| !val.is_empty())
                .collect();
            let twin_vals: HashSet<String> = twin_table
                .rows
                .iter()
                .filter_map(|row| row.get(twin_col_idx)?.as_display_string())
                .map(|val| val.trim().to_string())
                .filter(|val| !val.is_empty() && val != "[REDACTED]")
                .collect();

            let leaked_count = if strategy == MaskStrategy::TextRedact {
                let orig_tokens: HashSet<String> = orig_vals
                    .iter()
                    .flat_map(|text| extract_embedded_pii_tokens(text))
                    .collect();
                let twin_tokens: HashSet<String> = twin_vals
                    .iter()
                    .flat_map(|text| extract_embedded_pii_tokens(text))
                    .collect();
                orig_tokens.intersection(&twin_tokens).count()
            } else {
                orig_vals.intersection(&twin_vals).count()
            };

            if leaked_count > 0 {
                leaks.push(TwinLeakDetail {
                    table: table_name.clone(),
                    column: col.name.clone(),
                    strategy: strategy.as_str().to_string(),
                    leaked_count,
                });
            }
        }
    }

    let mut fk_checks = Vec::new();
    let mut fk_orphan_edges = 0usize;
    for edge in edges {
        let (Some(twin_child), Some(twin_parent)) = (
            twin_db.tables.get(&edge.from_table),
            twin_db.tables.get(&edge.to_table),
        ) else {
            continue;
        };
        let (Some(twin_child_idx), Some(twin_parent_idx)) = (
            twin_child.column_index(&edge.from_col),
            twin_parent.column_index(&edge.to_col),
        ) else {
            continue;
        };

        let twin_parent_keys: HashSet<String> = twin_parent
            .rows
            .iter()
            .filter_map(|row| row.get(twin_parent_idx)?.as_key_string())
            .map(|raw| normalize_key(&raw, edge.normalization.as_ref()))
            .collect();

        let twin_child_keys: HashSet<String> = twin_child
            .rows
            .iter()
            .filter_map(|row| row.get(twin_child_idx)?.as_key_string())
            .map(|raw| normalize_key(&raw, edge.normalization.as_ref()))
            .collect();

        let raw_orphans: usize = twin_child_keys
            .iter()
            .filter(|key| !twin_parent_keys.contains(*key))
            .count();

        let source_orphan_values = count_source_orphans(source_db, edge);
        let effective_orphans = if edge.inferred {
            raw_orphans.saturating_sub(source_orphan_values)
        } else {
            raw_orphans
        };
        if effective_orphans > 0 {
            fk_orphan_edges += 1;
            notes.push(format!(
                "orphan FK values on {}.{} -> {}.{}: {}",
                edge.from_table, edge.from_col, edge.to_table, edge.to_col, effective_orphans
            ));
        }
        fk_checks.push(OrphanEdgeCheck {
            from_table: edge.from_table.clone(),
            from_column: edge.from_col.clone(),
            to_table: edge.to_table.clone(),
            to_column: edge.to_col.clone(),
            inferred: edge.inferred,
            normalization: edge
                .normalization
                .as_ref()
                .map(|norm| norm.as_str().to_string()),
            checked_values: twin_child_keys.len(),
            orphan_values: effective_orphans,
            source_orphan_values,
        });
    }

    let pii_leaks_found: usize = leaks.iter().map(|leak| leak.leaked_count).sum();
    TwinVerifyReport {
        ok: pii_leaks_found == 0 && fk_orphan_edges == 0,
        verified_at: Utc::now().to_rfc3339(),
        tables_checked: twin_db.tables.len(),
        pii_columns_checked,
        pii_leaks_found,
        leaks,
        fk_edges_checked: fk_checks.len(),
        fk_orphan_edges,
        fk_checks,
        notes,
    }
}

fn count_source_orphans(source_db: &LoadedDatabase, edge: &RelEdge) -> usize {
    let (Some(src_child), Some(src_parent)) = (
        source_db.tables.get(&edge.from_table),
        source_db.tables.get(&edge.to_table),
    ) else {
        return 0;
    };
    let (Some(src_child_idx), Some(src_parent_idx)) = (
        src_child.column_index(&edge.from_col),
        src_parent.column_index(&edge.to_col),
    ) else {
        return 0;
    };
    let parent_keys: HashSet<String> = src_parent
        .rows
        .iter()
        .filter_map(|row| row.get(src_parent_idx)?.as_key_string())
        .map(|raw| normalize_key(&raw, edge.normalization.as_ref()))
        .collect();
    let child_keys: HashSet<String> = src_child
        .rows
        .iter()
        .filter_map(|row| row.get(src_child_idx)?.as_key_string())
        .map(|raw| normalize_key(&raw, edge.normalization.as_ref()))
        .collect();
    child_keys
        .iter()
        .filter(|key| !parent_keys.contains(*key))
        .count()
}

pub fn verify_twin(
    source: &str,
    twin: &str,
    mask_config: Option<&MaskConfig>,
    graph: Option<&DataGraph>,
    timeout_secs: u64,
) -> Result<TwinVerifyReport, TwinError> {
    let source_db = load_source_database(source, &[], &[])?;
    let twin_db = load_sqlite_database(twin)?;
    let owned_graph = match graph {
        Some(existing) => existing.clone(),
        None => {
            let opts = BuildOptions {
                timeout_secs,
                ..BuildOptions::default()
            };
            build_graph(source, std::path::Path::new("."), &opts)?
        }
    };
    let known_tables: Vec<String> = source_db.tables.keys().cloned().collect();
    let edges = build_edges(&owned_graph, &known_tables);
    let mask_plan = MaskPlan::build(&source_db, &edges, Some(&owned_graph), mask_config, true);
    Ok(verify_twin_databases(
        &source_db, &twin_db, &edges, &mask_plan,
    ))
}
