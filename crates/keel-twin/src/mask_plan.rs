use crate::graph_rel::{ColKey, RelEdge, fk_equivalence_classes};
use crate::source::{CellValue, ColumnDef, LoadedDatabase};
use keel_graph::DataGraph;
use maskkeel::config::MaskConfig;
use maskkeel::engine::{MaskEngine, MaskStrategy, detect_table_column_pii};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct MaskPlan {
    pub strategies: HashMap<ColKey, MaskStrategy>,
    pub propagated_columns: BTreeMap<String, Vec<String>>,
}

impl MaskPlan {
    pub fn build(
        db: &LoadedDatabase,
        edges: &[RelEdge],
        graph: Option<&DataGraph>,
        explicit_config: Option<&MaskConfig>,
        auto_mask: bool,
    ) -> Self {
        let mut strategies: HashMap<ColKey, MaskStrategy> = HashMap::new();
        let mut explicit_keep: HashSet<ColKey> = HashSet::new();

        if let Some(graph) = graph {
            let graph_cfg = graph.to_mask_config();
            for (table_name, table) in &db.tables {
                for col in &table.schema.columns {
                    if let Some(strat) = graph_cfg.resolve_strategy(table_name, &col.name)
                        && strat != MaskStrategy::Keep
                    {
                        strategies.insert(col_key(table_name, &col.name), strat);
                    }
                }
            }
        }

        if auto_mask {
            for (table_name, table) in &db.tables {
                for (col_idx, col) in table.schema.columns.iter().enumerate() {
                    let key = col_key(table_name, &col.name);
                    if strategies.contains_key(&key) {
                        continue;
                    }
                    let samples: Vec<String> = table
                        .rows
                        .iter()
                        .take(200)
                        .filter_map(|row| row.get(col_idx)?.as_display_string())
                        .collect();
                    if let Some(det) =
                        detect_table_column_pii(table_name, &col.name, &samples, col.is_integer)
                        && det.recommended_strategy != MaskStrategy::Keep
                    {
                        strategies.insert(key, det.recommended_strategy);
                    }
                }
            }
        }

        if let Some(cfg) = explicit_config {
            for (table_name, table) in &db.tables {
                for col in &table.schema.columns {
                    if let Some(strat) = cfg.resolve_strategy(table_name, &col.name) {
                        let key = col_key(table_name, &col.name);
                        if strat == MaskStrategy::Keep {
                            strategies.remove(&key);
                            explicit_keep.insert(key);
                        } else {
                            strategies.insert(key, strat);
                        }
                    }
                }
            }
        }

        let mut col_meta: HashMap<ColKey, (String, String, bool)> = HashMap::new();
        for (table_name, table) in &db.tables {
            for col in &table.schema.columns {
                col_meta.insert(
                    col_key(table_name, &col.name),
                    (table_name.clone(), col.name.clone(), col.is_integer),
                );
            }
        }

        let mut propagated_columns: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for class in fk_equivalence_classes(edges) {
            let dominant = class
                .iter()
                .filter_map(|member| strategies.get(member).copied())
                .find(|strat| *strat != MaskStrategy::Keep);
            let Some(strat) = dominant else {
                continue;
            };
            for member in &class {
                if strategies.contains_key(member) || explicit_keep.contains(member) {
                    continue;
                }
                let Some((table_name, col_name, is_integer)) = col_meta.get(member) else {
                    continue;
                };
                let adapted = adapt_strategy_for_column(strat, *is_integer);
                strategies.insert(member.clone(), adapted);
                propagated_columns
                    .entry(table_name.clone())
                    .or_default()
                    .push(format!("{col_name}:{}", adapted.as_str()));
            }
        }
        for cols in propagated_columns.values_mut() {
            cols.sort();
            cols.dedup();
        }

        Self {
            strategies,
            propagated_columns,
        }
    }

    pub fn strategy_for(&self, table: &str, col: &str) -> MaskStrategy {
        self.strategies
            .get(&col_key(table, col))
            .copied()
            .unwrap_or(MaskStrategy::Keep)
    }
}

fn col_key(table: &str, col: &str) -> ColKey {
    (table.to_ascii_lowercase(), col.to_ascii_lowercase())
}

fn adapt_strategy_for_column(strategy: MaskStrategy, is_integer: bool) -> MaskStrategy {
    match strategy {
        MaskStrategy::Id | MaskStrategy::IntId => {
            if is_integer {
                MaskStrategy::IntId
            } else {
                MaskStrategy::Id
            }
        }
        other => other,
    }
}

pub fn mask_cell(
    cell: &CellValue,
    col: &ColumnDef,
    strategy: MaskStrategy,
    engine: &MaskEngine,
) -> CellValue {
    if strategy == MaskStrategy::Keep {
        return cell.clone();
    }
    if strategy == MaskStrategy::Null {
        return CellValue::Null;
    }
    match cell {
        CellValue::Null => CellValue::Null,
        CellValue::Blob(_) => CellValue::Null,
        CellValue::Integer(val) => match strategy {
            MaskStrategy::IntId | MaskStrategy::Id => engine
                .mask_i64(*val, strategy)
                .map_or(CellValue::Null, CellValue::Integer),
            _ => engine
                .mask_str(&val.to_string(), strategy)
                .map_or(CellValue::Null, CellValue::Text),
        },
        CellValue::Real(val) => {
            if col.is_integer {
                engine
                    .mask_i64(*val as i64, strategy)
                    .map_or(CellValue::Null, CellValue::Integer)
            } else {
                engine
                    .mask_str(&format!("{val}"), strategy)
                    .map_or(CellValue::Null, CellValue::Text)
            }
        }
        CellValue::Text(text) => {
            if strategy == MaskStrategy::TextRedact {
                let trimmed = text.trim();
                if (trimmed.starts_with('{') || trimmed.starts_with('['))
                    && let Ok(parsed) = serde_json::from_str::<serde_json::Value>(trimmed)
                {
                    let scrubbed = engine.mask_json_recursive(&parsed);
                    if let Ok(serialized) = serde_json::to_string(&scrubbed) {
                        return CellValue::Text(serialized);
                    }
                }
                return CellValue::Text(engine.mask_free_text(text));
            }
            engine
                .mask_str(text, strategy)
                .map_or(CellValue::Null, CellValue::Text)
        }
    }
}
