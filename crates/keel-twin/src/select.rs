use crate::error::TwinError;
use crate::graph_rel::RelEdge;
use crate::model::{EdgeCaseStats, TwinOptions};
use crate::source::{CellValue, LoadedDatabase, LoadedTable, normalize_key};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub struct SelectionResult {
    pub selected_rows: BTreeMap<String, BTreeSet<usize>>,
    pub edge_cases_by_table: BTreeMap<String, EdgeCaseStats>,
    pub total_edge_cases: EdgeCaseStats,
}

pub fn select_rows(
    db: &LoadedDatabase,
    edges: &[RelEdge],
    opts: &TwinOptions,
) -> Result<SelectionResult, TwinError> {
    if opts.around.is_empty() {
        Ok(select_stratified(db, edges, opts))
    } else {
        select_around(db, edges, opts)
    }
}

pub fn deterministic_rank(seed: u64, table: &str, row_idx: usize) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(seed.to_le_bytes());
    hasher.update(b":");
    hasher.update(table.as_bytes());
    hasher.update(b":");
    hasher.update((row_idx as u64).to_le_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    u64::from_be_bytes(bytes)
}

pub fn select_edge_case_rows(table: &LoadedTable) -> (BTreeSet<usize>, EdgeCaseStats) {
    let total_rows = table.rows.len();
    if total_rows == 0 {
        return (BTreeSet::new(), EdgeCaseStats::default());
    }

    let mut null_rows = BTreeSet::new();
    let mut numeric_extreme_rows = BTreeSet::new();
    let mut rare_category_rows = BTreeSet::new();
    let mut text_outlier_rows = BTreeSet::new();

    for (col_idx, col) in table.schema.columns.iter().enumerate() {
        if col.nullable {
            let mut found = 0usize;
            for (row_idx, row) in table.rows.iter().enumerate() {
                if row.get(col_idx).is_some_and(CellValue::is_null) {
                    null_rows.insert(row_idx);
                    found += 1;
                    if found >= 2 {
                        break;
                    }
                }
            }
        }

        if col.is_numeric {
            let mut min_pair: Option<(f64, usize)> = None;
            let mut max_pair: Option<(f64, usize)> = None;
            let mut zero_row: Option<usize> = None;
            let mut neg_row: Option<usize> = None;
            for (row_idx, row) in table.rows.iter().enumerate() {
                let Some(val) = row
                    .get(col_idx)
                    .and_then(|cell| cell.as_f64(col.is_numeric))
                else {
                    continue;
                };
                if min_pair.is_none_or(|(min_v, _)| val < min_v) {
                    min_pair = Some((val, row_idx));
                }
                if max_pair.is_none_or(|(max_v, _)| val > max_v) {
                    max_pair = Some((val, row_idx));
                }
                if zero_row.is_none() && val == 0.0 {
                    zero_row = Some(row_idx);
                }
                if neg_row.is_none() && val < 0.0 {
                    neg_row = Some(row_idx);
                }
            }
            if let Some((_, idx)) = min_pair {
                numeric_extreme_rows.insert(idx);
            }
            if let Some((_, idx)) = max_pair {
                numeric_extreme_rows.insert(idx);
            }
            if let Some(idx) = zero_row {
                numeric_extreme_rows.insert(idx);
            }
            if let Some(idx) = neg_row {
                numeric_extreme_rows.insert(idx);
            }
        } else {
            let mut freq: HashMap<&str, (usize, usize)> = HashMap::new();
            let mut empty_row: Option<usize> = None;
            let mut whitespace_row: Option<usize> = None;
            let mut longest: Option<(usize, usize)> = None;
            let mut shortest: Option<usize> = None;

            for (row_idx, row) in table.rows.iter().enumerate() {
                let Some(CellValue::Text(text)) = row.get(col_idx) else {
                    continue;
                };
                let len = text.chars().count();
                if text.is_empty() {
                    if empty_row.is_none() {
                        empty_row = Some(row_idx);
                    }
                    continue;
                }
                if text.trim().is_empty() {
                    if whitespace_row.is_none() {
                        whitespace_row = Some(row_idx);
                    }
                    continue;
                }
                if longest.is_none_or(|(max_len, _)| len > max_len) {
                    longest = Some((len, row_idx));
                }
                if shortest.is_none_or(|min_len| len < min_len) {
                    shortest = Some(len);
                }
                if freq.len() <= 55 {
                    freq.entry(text.as_str())
                        .and_modify(|(count, _)| *count += 1)
                        .or_insert((1, row_idx));
                }
            }

            if let Some(idx) = empty_row {
                text_outlier_rows.insert(idx);
            }
            if let Some(idx) = whitespace_row {
                text_outlier_rows.insert(idx);
            }
            if let (Some((max_len, idx)), Some(min_len)) = (longest, shortest)
                && max_len > min_len
            {
                text_outlier_rows.insert(idx);
            }

            if (2..=50).contains(&freq.len()) && total_rows >= 10 {
                let mut rare: Vec<(usize, &str, usize)> = freq
                    .into_iter()
                    .filter(|(_, (count, _))| {
                        let pct = (*count as f64) * 100.0 / (total_rows as f64);
                        pct < 5.0 || (total_rows >= 20 && *count <= 2)
                    })
                    .map(|(val, (count, first_row))| (count, val, first_row))
                    .collect();
                rare.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
                for (_, _, row_idx) in rare.into_iter().take(10) {
                    rare_category_rows.insert(row_idx);
                }
            }
        }
    }

    let mut all = BTreeSet::new();
    all.extend(&null_rows);
    all.extend(&numeric_extreme_rows);
    all.extend(&rare_category_rows);
    all.extend(&text_outlier_rows);

    let stats = EdgeCaseStats {
        null_rows: null_rows.len(),
        numeric_extreme_rows: numeric_extreme_rows.len(),
        rare_category_rows: rare_category_rows.len(),
        text_outlier_rows: text_outlier_rows.len(),
        total_edge_case_rows: all.len(),
    };
    (all, stats)
}

fn select_stratified(
    db: &LoadedDatabase,
    edges: &[RelEdge],
    opts: &TwinOptions,
) -> SelectionResult {
    let tables_with_outgoing_fk: HashSet<&str> =
        edges.iter().map(|edge| edge.from_table.as_str()).collect();
    let mut selected_rows: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    let mut edge_cases_by_table: BTreeMap<String, EdgeCaseStats> = BTreeMap::new();
    let mut total_edge_cases = EdgeCaseStats::default();

    for (table_name, table) in &db.tables {
        let total = table.rows.len();
        if total == 0 {
            selected_rows.insert(table_name.clone(), BTreeSet::new());
            edge_cases_by_table.insert(table_name.clone(), EdgeCaseStats::default());
            continue;
        }

        let is_lookup = !tables_with_outgoing_fk.contains(table_name.as_str())
            && total <= opts.lookup_threshold;
        let budget = compute_table_budget(total, is_lookup, opts);

        let (edge_indices, raw_stats) = if opts.preserve_edge_cases {
            select_edge_case_rows(table)
        } else {
            (BTreeSet::new(), EdgeCaseStats::default())
        };

        let mut picked = BTreeSet::new();
        if budget >= total {
            picked.extend(0..total);
        } else {
            for idx in &edge_indices {
                if picked.len() >= budget {
                    break;
                }
                picked.insert(*idx);
            }
            if picked.len() < budget {
                let mut candidates: Vec<(u64, usize)> = (0..total)
                    .filter(|idx| !picked.contains(idx))
                    .map(|idx| (deterministic_rank(opts.seed, table_name, idx), idx))
                    .collect();
                candidates.sort_by_key(|&(rank, idx)| (rank, idx));
                for (_, idx) in candidates.into_iter().take(budget - picked.len()) {
                    picked.insert(idx);
                }
            }
        }

        let retained_edge_count = edge_indices
            .iter()
            .filter(|idx| picked.contains(idx))
            .count();
        let stats = if retained_edge_count == edge_indices.len() {
            raw_stats
        } else {
            EdgeCaseStats {
                null_rows: raw_stats.null_rows.min(retained_edge_count),
                numeric_extreme_rows: raw_stats.numeric_extreme_rows.min(retained_edge_count),
                rare_category_rows: raw_stats.rare_category_rows.min(retained_edge_count),
                text_outlier_rows: raw_stats.text_outlier_rows.min(retained_edge_count),
                total_edge_case_rows: retained_edge_count,
            }
        };
        total_edge_cases.add(&stats);
        edge_cases_by_table.insert(table_name.clone(), stats);
        selected_rows.insert(table_name.clone(), picked);
    }

    run_parent_closure(db, edges, &mut selected_rows);

    SelectionResult {
        selected_rows,
        edge_cases_by_table,
        total_edge_cases,
    }
}

fn compute_table_budget(total: usize, is_lookup: bool, opts: &TwinOptions) -> usize {
    if is_lookup && opts.sample_pct.is_none() {
        return total;
    }
    let from_pct = opts
        .sample_pct
        .map(|pct| (((total as f64) * pct / 100.0).ceil() as usize).max(1));
    match (opts.rows_per_table, from_pct) {
        (Some(rows), Some(pct_rows)) => rows.min(pct_rows).min(total),
        (Some(rows), None) => rows.min(total),
        (None, Some(pct_rows)) => pct_rows.min(total),
        (None, None) => 500usize.min(total),
    }
}

fn select_around(
    db: &LoadedDatabase,
    edges: &[RelEdge],
    opts: &TwinOptions,
) -> Result<SelectionResult, TwinError> {
    let mut selected_rows: BTreeMap<String, BTreeSet<usize>> = db
        .tables
        .keys()
        .map(|name| (name.clone(), BTreeSet::new()))
        .collect();
    let mut edge_cases_by_table: BTreeMap<String, EdgeCaseStats> = db
        .tables
        .keys()
        .map(|name| (name.clone(), EdgeCaseStats::default()))
        .collect();
    let mut total_edge_cases = EdgeCaseStats::default();
    let mut frontier: BTreeMap<(String, Option<usize>), BTreeSet<usize>> = BTreeMap::new();

    for target in &opts.around {
        let Some(table_key) = db.resolve_table_key(&target.table) else {
            return Err(TwinError::TargetNotFound {
                table: target.table.clone(),
                column: target.column.clone(),
                value: target.value.clone(),
            });
        };
        let Some(table) = db.tables.get(&table_key) else {
            return Err(TwinError::TargetNotFound {
                table: target.table.clone(),
                column: target.column.clone(),
                value: target.value.clone(),
            });
        };
        let Some(col_idx) = table.column_index(&target.column) else {
            return Err(TwinError::TargetNotFound {
                table: target.table.clone(),
                column: target.column.clone(),
                value: target.value.clone(),
            });
        };

        let mut matched = find_matching_rows(table, col_idx, &target.value, None);
        if matched.is_empty() {
            for edge in edges {
                let applies = (edge.from_table == table_key
                    && edge.from_col.eq_ignore_ascii_case(&target.column))
                    || (edge.to_table == table_key
                        && edge.to_col.eq_ignore_ascii_case(&target.column));
                if applies && edge.normalization.is_some() {
                    matched = find_matching_rows(
                        table,
                        col_idx,
                        &target.value,
                        edge.normalization.as_ref(),
                    );
                    if !matched.is_empty() {
                        break;
                    }
                }
            }
        }
        if matched.is_empty() {
            return Err(TwinError::TargetNotFound {
                table: target.table.clone(),
                column: target.column.clone(),
                value: target.value.clone(),
            });
        }

        let table_selected = selected_rows.entry(table_key.clone()).or_default();
        let table_frontier = frontier.entry((table_key.clone(), None)).or_default();
        for idx in matched {
            table_selected.insert(idx);
            table_frontier.insert(idx);
        }

        if opts.peers > 0 {
            let (edge_indices, raw_stats) = if opts.preserve_edge_cases {
                select_edge_case_rows(table)
            } else {
                (BTreeSet::new(), EdgeCaseStats::default())
            };
            let mut added_peers = 0usize;
            for idx in &edge_indices {
                if added_peers >= opts.peers {
                    break;
                }
                if table_selected.insert(*idx) {
                    table_frontier.insert(*idx);
                    added_peers += 1;
                }
            }
            if added_peers < opts.peers {
                let mut candidates: Vec<(u64, usize)> = (0..table.rows.len())
                    .filter(|idx| !table_selected.contains(idx))
                    .map(|idx| (deterministic_rank(opts.seed, &table_key, idx), idx))
                    .collect();
                candidates.sort_by_key(|&(rank, idx)| (rank, idx));
                for (_, idx) in candidates.into_iter().take(opts.peers - added_peers) {
                    if table_selected.insert(idx) {
                        table_frontier.insert(idx);
                    }
                }
            }
            let retained = edge_indices
                .iter()
                .filter(|idx| table_selected.contains(idx))
                .count();
            if retained > 0 {
                let stats = EdgeCaseStats {
                    null_rows: raw_stats.null_rows.min(retained),
                    numeric_extreme_rows: raw_stats.numeric_extreme_rows.min(retained),
                    rare_category_rows: raw_stats.rare_category_rows.min(retained),
                    text_outlier_rows: raw_stats.text_outlier_rows.min(retained),
                    total_edge_case_rows: retained,
                };
                total_edge_cases.add(&stats);
                edge_cases_by_table.insert(table_key, stats);
            }
        }
    }

    for _hop in 0..opts.hops {
        let mut next_frontier: BTreeMap<(String, Option<usize>), BTreeSet<usize>> = BTreeMap::new();
        for ((src_table_name, arrived_upward_edge), src_indices) in &frontier {
            if src_indices.is_empty() {
                continue;
            }
            let Some(src_table) = db.tables.get(src_table_name) else {
                continue;
            };
            for (edge_idx, edge) in edges.iter().enumerate() {
                if edge.from_table == *src_table_name {
                    expand_edge(
                        &EdgeHop {
                            src_table,
                            src_indices,
                            src_col: &edge.from_col,
                            dst_table_name: &edge.to_table,
                            dst_col: &edge.to_col,
                            transform: edge.normalization.as_ref(),
                            upward_edge_tag: Some(edge_idx),
                        },
                        db,
                        &mut selected_rows,
                        &mut next_frontier,
                    );
                }
                if edge.to_table == *src_table_name && *arrived_upward_edge != Some(edge_idx) {
                    expand_edge(
                        &EdgeHop {
                            src_table,
                            src_indices,
                            src_col: &edge.to_col,
                            dst_table_name: &edge.from_table,
                            dst_col: &edge.from_col,
                            transform: edge.normalization.as_ref(),
                            upward_edge_tag: None,
                        },
                        db,
                        &mut selected_rows,
                        &mut next_frontier,
                    );
                }
            }
        }
        if next_frontier.values().all(BTreeSet::is_empty) {
            break;
        }
        frontier = next_frontier;
    }

    run_parent_closure(db, edges, &mut selected_rows);

    Ok(SelectionResult {
        selected_rows,
        edge_cases_by_table,
        total_edge_cases,
    })
}

fn find_matching_rows(
    table: &LoadedTable,
    col_idx: usize,
    value: &str,
    transform: Option<&keel_graph::NormalizationTransform>,
) -> Vec<usize> {
    let target_key = normalize_key(value, transform);
    table
        .rows
        .iter()
        .enumerate()
        .filter_map(|(idx, row)| {
            let cell = row.get(col_idx)?.as_key_string()?;
            (normalize_key(&cell, transform) == target_key).then_some(idx)
        })
        .collect()
}

struct EdgeHop<'a> {
    src_table: &'a LoadedTable,
    src_indices: &'a BTreeSet<usize>,
    src_col: &'a str,
    dst_table_name: &'a str,
    dst_col: &'a str,
    transform: Option<&'a keel_graph::NormalizationTransform>,
    upward_edge_tag: Option<usize>,
}

fn expand_edge(
    hop: &EdgeHop<'_>,
    db: &LoadedDatabase,
    selected_rows: &mut BTreeMap<String, BTreeSet<usize>>,
    next_frontier: &mut BTreeMap<(String, Option<usize>), BTreeSet<usize>>,
) {
    let Some(src_col_idx) = hop.src_table.column_index(hop.src_col) else {
        return;
    };
    let Some(dst_table) = db.tables.get(hop.dst_table_name) else {
        return;
    };
    let Some(dst_col_idx) = dst_table.column_index(hop.dst_col) else {
        return;
    };

    let keys: HashSet<String> = hop
        .src_indices
        .iter()
        .filter_map(|&row_idx| {
            hop.src_table
                .rows
                .get(row_idx)?
                .get(src_col_idx)?
                .as_key_string()
                .map(|raw| normalize_key(&raw, hop.transform))
        })
        .collect();
    if keys.is_empty() {
        return;
    }

    let dst_selected = selected_rows
        .entry(hop.dst_table_name.to_string())
        .or_default();
    let dst_frontier = next_frontier
        .entry((hop.dst_table_name.to_string(), hop.upward_edge_tag))
        .or_default();

    for (row_idx, row) in dst_table.rows.iter().enumerate() {
        if dst_selected.contains(&row_idx) {
            continue;
        }
        let Some(raw) = row.get(dst_col_idx).and_then(CellValue::as_key_string) else {
            continue;
        };
        if keys.contains(&normalize_key(&raw, hop.transform)) {
            dst_selected.insert(row_idx);
            dst_frontier.insert(row_idx);
        }
    }
}

fn run_parent_closure(
    db: &LoadedDatabase,
    edges: &[RelEdge],
    selected_rows: &mut BTreeMap<String, BTreeSet<usize>>,
) {
    for _round in 0..32 {
        let mut added_any = false;
        for edge in edges {
            let Some(child_table) = db.tables.get(&edge.from_table) else {
                continue;
            };
            let Some(parent_table) = db.tables.get(&edge.to_table) else {
                continue;
            };
            let Some(child_col_idx) = child_table.column_index(&edge.from_col) else {
                continue;
            };
            let Some(parent_col_idx) = parent_table.column_index(&edge.to_col) else {
                continue;
            };
            let Some(child_indices) = selected_rows.get(&edge.from_table) else {
                continue;
            };
            if child_indices.is_empty() {
                continue;
            }
            let needed_keys: HashSet<String> = child_indices
                .iter()
                .filter_map(|&row_idx| {
                    child_table
                        .rows
                        .get(row_idx)?
                        .get(child_col_idx)?
                        .as_key_string()
                        .map(|raw| normalize_key(&raw, edge.normalization.as_ref()))
                })
                .collect();
            if needed_keys.is_empty() {
                continue;
            }

            let parent_selected = selected_rows.entry(edge.to_table.clone()).or_default();
            for (row_idx, row) in parent_table.rows.iter().enumerate() {
                if parent_selected.contains(&row_idx) {
                    continue;
                }
                let Some(raw) = row.get(parent_col_idx).and_then(CellValue::as_key_string) else {
                    continue;
                };
                if needed_keys.contains(&normalize_key(&raw, edge.normalization.as_ref())) {
                    parent_selected.insert(row_idx);
                    added_any = true;
                }
            }
        }
        if !added_any {
            break;
        }
    }
}
