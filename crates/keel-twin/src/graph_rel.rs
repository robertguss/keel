use keel_graph::{DataGraph, NormalizationTransform};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

#[derive(Debug, Clone)]
pub struct RelEdge {
    pub from_table: String,
    pub from_col: String,
    pub to_table: String,
    pub to_col: String,
    pub inferred: bool,
    pub normalization: Option<NormalizationTransform>,
}

pub fn build_edges(graph: &DataGraph, known_tables: &[String]) -> Vec<RelEdge> {
    let mut table_lookup: HashMap<String, String> = HashMap::new();
    for table in known_tables {
        table_lookup.insert(table.to_ascii_lowercase(), table.clone());
        if let Some((_, bare)) = table.rsplit_once('.') {
            table_lookup
                .entry(bare.to_ascii_lowercase())
                .or_insert_with(|| table.clone());
        }
    }

    let mut edges = Vec::new();
    let mut seen: BTreeSet<(String, String, String, String)> = BTreeSet::new();

    for fk in &graph.declared_fks {
        let Some(from_table) = resolve_table_name(&table_lookup, &fk.from_schema, &fk.from_table)
        else {
            continue;
        };
        let Some(to_table) = resolve_table_name(&table_lookup, &fk.to_schema, &fk.to_table) else {
            continue;
        };
        let key = (
            from_table.to_ascii_lowercase(),
            fk.from_column.to_ascii_lowercase(),
            to_table.to_ascii_lowercase(),
            fk.to_column.to_ascii_lowercase(),
        );
        if seen.insert(key) {
            edges.push(RelEdge {
                from_table,
                from_col: fk.from_column.clone(),
                to_table,
                to_col: fk.to_column.clone(),
                inferred: false,
                normalization: None,
            });
        }
    }

    for inf in &graph.inferred_fks {
        let Some(from_table) = resolve_table_name(&table_lookup, &inf.from_schema, &inf.from_table)
        else {
            continue;
        };
        let Some(to_table) = resolve_table_name(&table_lookup, &inf.to_schema, &inf.to_table)
        else {
            continue;
        };
        let key = (
            from_table.to_ascii_lowercase(),
            inf.from_column.to_ascii_lowercase(),
            to_table.to_ascii_lowercase(),
            inf.to_column.to_ascii_lowercase(),
        );
        if seen.insert(key) {
            edges.push(RelEdge {
                from_table,
                from_col: inf.from_column.clone(),
                to_table,
                to_col: inf.to_column.clone(),
                inferred: true,
                normalization: inf.normalization.clone(),
            });
        }
    }

    edges
}

fn resolve_table_name(
    lookup: &HashMap<String, String>,
    schema: &str,
    table: &str,
) -> Option<String> {
    if !schema.is_empty() && !schema.eq_ignore_ascii_case("main") {
        let qualified = format!("{schema}.{table}").to_ascii_lowercase();
        if let Some(found) = lookup.get(&qualified) {
            return Some(found.clone());
        }
    }
    lookup.get(&table.to_ascii_lowercase()).cloned()
}

pub fn topo_sort_tables(tables: &[String], edges: &[RelEdge]) -> Vec<String> {
    let mut in_degree: BTreeMap<String, usize> = BTreeMap::new();
    let mut children: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for table in tables {
        in_degree.insert(table.clone(), 0);
        children.entry(table.clone()).or_default();
    }
    for edge in edges {
        if edge.from_table == edge.to_table {
            continue;
        }
        if !in_degree.contains_key(&edge.from_table) || !in_degree.contains_key(&edge.to_table) {
            continue;
        }
        if children
            .entry(edge.to_table.clone())
            .or_default()
            .insert(edge.from_table.clone())
            && let Some(deg) = in_degree.get_mut(&edge.from_table)
        {
            *deg += 1;
        }
    }

    let mut ready = VecDeque::new();
    for (table, &deg) in &in_degree {
        if deg == 0 {
            ready.push_back(table.clone());
        }
    }

    let mut ordered = Vec::with_capacity(tables.len());
    while let Some(table) = ready.pop_front() {
        ordered.push(table.clone());
        if let Some(kids) = children.get(&table) {
            for kid in kids {
                if let Some(deg) = in_degree.get_mut(kid) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        ready.push_back(kid.clone());
                    }
                }
            }
        }
    }

    let placed: BTreeSet<String> = ordered.iter().cloned().collect();
    let mut remaining: Vec<String> = tables
        .iter()
        .filter(|table| !placed.contains(*table))
        .cloned()
        .collect();
    remaining.sort();
    ordered.extend(remaining);
    ordered
}

pub type ColKey = (String, String);

pub fn fk_equivalence_classes(edges: &[RelEdge]) -> Vec<Vec<ColKey>> {
    let mut parent: HashMap<ColKey, ColKey> = HashMap::new();
    for edge in edges {
        let a = (
            edge.from_table.to_ascii_lowercase(),
            edge.from_col.to_ascii_lowercase(),
        );
        let b = (
            edge.to_table.to_ascii_lowercase(),
            edge.to_col.to_ascii_lowercase(),
        );
        parent.entry(a.clone()).or_insert_with(|| a.clone());
        parent.entry(b.clone()).or_insert_with(|| b.clone());
        union(&mut parent, &a, &b);
    }

    let mut groups: BTreeMap<ColKey, Vec<ColKey>> = BTreeMap::new();
    let keys: Vec<ColKey> = parent.keys().cloned().collect();
    for key in keys {
        let root = find(&mut parent, &key);
        groups.entry(root).or_default().push(key);
    }
    groups
        .into_values()
        .map(|mut members| {
            members.sort();
            members.dedup();
            members
        })
        .collect()
}

fn find(parent: &mut HashMap<ColKey, ColKey>, key: &ColKey) -> ColKey {
    let current = parent.get(key).cloned().unwrap_or_else(|| key.clone());
    if current == *key {
        return current;
    }
    let root = find(parent, &current);
    parent.insert(key.clone(), root.clone());
    root
}

fn union(parent: &mut HashMap<ColKey, ColKey>, a: &ColKey, b: &ColKey) {
    let ra = find(parent, a);
    let rb = find(parent, b);
    if ra != rb {
        parent.insert(rb, ra);
    }
}
