use crate::error::FuzzError;
use crate::model::MutationKind;
use crate::sandbox::{SandboxSource, qid};
use rusqlite::types::Value as SqlVal;
use sqlparser::ast::{
    BinaryOperator, Expr, FunctionArg, FunctionArgExpr, FunctionArguments, InTarget,
    JoinConstraint, JoinOperator, Query, Select, SelectItem, SetExpr, Statement, TableFactor,
};
use sqlparser::dialect::{PostgreSqlDialect, SQLiteDialect};
use sqlparser::parser::Parser;
use std::collections::{BTreeSet, HashSet};

#[derive(Debug, Clone, Default)]
pub struct QueryRefs {
    pub referenced_tables: Vec<String>,
    pub joined_tables: Vec<String>,
    pub referenced_columns: HashSet<String>,
    pub has_not_in: bool,
    pub has_division: bool,
    pub has_inner_join: bool,
    pub has_aggregate: bool,
}

#[derive(Debug, Clone)]
pub struct Scenario {
    pub mutation: MutationKind,
    pub target: String,
    pub description: String,
    pub sql_steps: Vec<String>,
}

pub fn analyze_query(sql: &str, source: &SandboxSource) -> Result<QueryRefs, FuzzError> {
    let sqlite = SQLiteDialect {};
    let postgres = PostgreSqlDialect {};
    let statements = Parser::parse_sql(&sqlite, sql)
        .or_else(|_| Parser::parse_sql(&postgres, sql))
        .map_err(|error| FuzzError::Parse {
            detail: error.to_string(),
        })?;
    if statements.len() != 1 {
        return Err(FuzzError::config(
            "keel fuzz expects a single read-only SELECT/WITH query",
            "Pass a single SELECT statement (no DDL/DML).",
        ));
    }
    let Statement::Query(query) = &statements[0] else {
        return Err(FuzzError::config(
            "keel fuzz only supports read-only SELECT/WITH queries",
            "Remove INSERT/UPDATE/DELETE/DDL statements before fuzzing.",
        ));
    };

    let mut raw_tables = BTreeSet::new();
    let mut raw_joined = BTreeSet::new();
    let mut refs = QueryRefs::default();
    walk_query(query, &mut raw_tables, &mut raw_joined, &mut refs);

    let mut resolved_tables = BTreeSet::new();
    for raw in raw_tables {
        if let Some(actual) = source.resolve_table_name(&raw) {
            resolved_tables.insert(actual);
        }
    }
    let mut resolved_joined = BTreeSet::new();
    for raw in raw_joined {
        if let Some(actual) = source.resolve_table_name(&raw) {
            resolved_joined.insert(actual);
        }
    }

    refs.referenced_tables = resolved_tables.into_iter().collect();
    refs.joined_tables = resolved_joined.into_iter().collect();
    Ok(refs)
}

pub fn generate_scenarios(
    refs: &QueryRefs,
    source: &SandboxSource,
    enabled: &[MutationKind],
) -> Vec<Scenario> {
    let tables: Vec<String> = if refs.referenced_tables.is_empty() {
        source.tables.keys().take(4).cloned().collect()
    } else {
        refs.referenced_tables.clone()
    };

    let mut scenarios = Vec::new();

    if enabled.contains(&MutationKind::NullInjection) {
        let mut count = 0usize;
        for table_name in &tables {
            let Some(table) = source.tables.get(table_name) else {
                continue;
            };
            if table.rows.is_empty() {
                continue;
            }
            for col in &table.columns {
                if !refs.referenced_columns.is_empty()
                    && !refs
                        .referenced_columns
                        .contains(&col.name.to_ascii_lowercase())
                {
                    continue;
                }
                if count >= 6 {
                    break;
                }
                let tq = qid(table_name);
                let cq = qid(&col.name);
                scenarios.push(Scenario {
                    mutation: MutationKind::NullInjection,
                    target: format!("{table_name}.{}", col.name),
                    description: format!("Set {table_name}.{} = NULL on first row", col.name),
                    sql_steps: vec![format!(
                        "UPDATE {tq} SET {cq} = NULL WHERE rowid = (SELECT MIN(rowid) FROM {tq})"
                    )],
                });
                count += 1;
            }
        }
    }

    if enabled.contains(&MutationKind::DuplicateJoinKey) {
        let dup_targets: Vec<String> = if refs.joined_tables.is_empty() {
            tables.iter().take(2).cloned().collect()
        } else {
            refs.joined_tables.iter().take(4).cloned().collect()
        };
        for table_name in dup_targets {
            let Some(table) = source.tables.get(&table_name) else {
                continue;
            };
            if table.rows.is_empty() {
                continue;
            }
            let tq = qid(&table_name);
            scenarios.push(Scenario {
                mutation: MutationKind::DuplicateJoinKey,
                target: table_name.clone(),
                description: format!("Duplicate first row in {table_name} to probe 1:N fanout"),
                sql_steps: vec![format!(
                    "INSERT INTO {tq} SELECT * FROM {tq} WHERE rowid = (SELECT MIN(rowid) FROM {tq})"
                )],
            });
        }
    }

    if enabled.contains(&MutationKind::EmptyTable) {
        for table_name in tables.iter().take(4) {
            let Some(table) = source.tables.get(table_name) else {
                continue;
            };
            if table.rows.is_empty() {
                continue;
            }
            let tq = qid(table_name);
            scenarios.push(Scenario {
                mutation: MutationKind::EmptyTable,
                target: table_name.clone(),
                description: format!("Delete all rows from {table_name}"),
                sql_steps: vec![format!("DELETE FROM {tq}")],
            });
        }
    }

    if enabled.contains(&MutationKind::ZeroAndNegativeValues) {
        let mut count = 0usize;
        for table_name in &tables {
            let Some(table) = source.tables.get(table_name) else {
                continue;
            };
            if table.rows.is_empty() {
                continue;
            }
            for col in &table.columns {
                if !col.is_numeric || col.is_primary_key {
                    continue;
                }
                if !refs.referenced_columns.is_empty()
                    && !refs
                        .referenced_columns
                        .contains(&col.name.to_ascii_lowercase())
                {
                    continue;
                }
                if count >= 5 {
                    break;
                }
                let tq = qid(table_name);
                let cq = qid(&col.name);
                let mut steps = vec![format!(
                    "UPDATE {tq} SET {cq} = 0 WHERE rowid = (SELECT MIN(rowid) FROM {tq})"
                )];
                if table.rows.len() > 1 {
                    steps.push(format!(
                        "UPDATE {tq} SET {cq} = -100 WHERE rowid = (SELECT MAX(rowid) FROM {tq})"
                    ));
                }
                scenarios.push(Scenario {
                    mutation: MutationKind::ZeroAndNegativeValues,
                    target: format!("{table_name}.{}", col.name),
                    description: format!(
                        "Inject 0 and -100 into numeric column {table_name}.{}",
                        col.name
                    ),
                    sql_steps: steps,
                });
                count += 1;
            }
        }
    }

    if enabled.contains(&MutationKind::CaseAndWhitespaceDrift) {
        let mut count = 0usize;
        for table_name in &tables {
            let Some(table) = source.tables.get(table_name) else {
                continue;
            };
            if table.rows.is_empty() {
                continue;
            }
            for (col_idx, col) in table.columns.iter().enumerate() {
                if col.is_numeric {
                    continue;
                }
                if !refs.referenced_columns.is_empty()
                    && !refs
                        .referenced_columns
                        .contains(&col.name.to_ascii_lowercase())
                {
                    continue;
                }
                let sample_text = table.rows.iter().find_map(|row| match row.get(col_idx) {
                    Some(SqlVal::Text(s)) if !s.trim().is_empty() => Some(s.as_str()),
                    _ => None,
                });
                let Some(sample) = sample_text else {
                    continue;
                };
                if count >= 5 {
                    break;
                }
                let tq = qid(table_name);
                let cq = qid(&col.name);
                let is_digits = sample.trim().bytes().all(|b| b.is_ascii_digit());
                let (desc, step) = if is_digits {
                    (
                        format!(
                            "Prefix leading zeros '00' on {table_name}.{} to probe unnormalized joins",
                            col.name
                        ),
                        format!(
                            "UPDATE {tq} SET {cq} = '00' || {cq} WHERE {cq} IS NOT NULL AND rowid = (SELECT MIN(rowid) FROM {tq})"
                        ),
                    )
                } else {
                    (
                        format!(
                            "Toggle case and add whitespace on {table_name}.{}",
                            col.name
                        ),
                        format!(
                            "UPDATE {tq} SET {cq} = ' ' || UPPER({cq}) || ' ' WHERE {cq} IS NOT NULL"
                        ),
                    )
                };
                scenarios.push(Scenario {
                    mutation: MutationKind::CaseAndWhitespaceDrift,
                    target: format!("{table_name}.{}", col.name),
                    description: desc,
                    sql_steps: vec![step],
                });
                count += 1;
            }
        }
    }

    if enabled.contains(&MutationKind::AllNullColumn) {
        let mut count = 0usize;
        for table_name in &tables {
            let Some(table) = source.tables.get(table_name) else {
                continue;
            };
            if table.rows.is_empty() {
                continue;
            }
            for col in &table.columns {
                if !col.nullable && !col.is_numeric {
                    continue;
                }
                if col.is_primary_key {
                    continue;
                }
                if !refs.referenced_columns.is_empty()
                    && !refs
                        .referenced_columns
                        .contains(&col.name.to_ascii_lowercase())
                {
                    continue;
                }
                if count >= 4 {
                    break;
                }
                let tq = qid(table_name);
                let cq = qid(&col.name);
                scenarios.push(Scenario {
                    mutation: MutationKind::AllNullColumn,
                    target: format!("{table_name}.{}", col.name),
                    description: format!("Set all rows of {table_name}.{} to NULL", col.name),
                    sql_steps: vec![format!("UPDATE {tq} SET {cq} = NULL")],
                });
                count += 1;
            }
        }
    }

    scenarios
}

fn walk_query(
    query: &Query,
    tables: &mut BTreeSet<String>,
    joined: &mut BTreeSet<String>,
    refs: &mut QueryRefs,
) {
    if let Some(with) = &query.with {
        for cte in &with.cte_tables {
            walk_query(&cte.query, tables, joined, refs);
        }
    }
    walk_set_expr(&query.body, tables, joined, refs);
}

fn walk_set_expr(
    body: &SetExpr,
    tables: &mut BTreeSet<String>,
    joined: &mut BTreeSet<String>,
    refs: &mut QueryRefs,
) {
    match body {
        SetExpr::Select(select) => walk_select(select, tables, joined, refs),
        SetExpr::Query(query) => walk_query(query, tables, joined, refs),
        SetExpr::SetOperation { left, right, .. } => {
            walk_set_expr(left, tables, joined, refs);
            walk_set_expr(right, tables, joined, refs);
        }
        _ => {}
    }
}

fn walk_select(
    select: &Select,
    tables: &mut BTreeSet<String>,
    joined: &mut BTreeSet<String>,
    refs: &mut QueryRefs,
) {
    for item in &select.projection {
        match item {
            SelectItem::UnnamedExpr(expr) | SelectItem::ExprWithAlias { expr, .. } => {
                walk_expr(expr, tables, joined, refs);
            }
            _ => {}
        }
    }
    for from in &select.from {
        walk_table_factor(&from.relation, tables, joined, refs, false);
        for join in &from.joins {
            let is_inner = matches!(
                join.join_operator,
                JoinOperator::Join(_) | JoinOperator::Inner(_)
            );
            if is_inner {
                refs.has_inner_join = true;
            }
            walk_table_factor(&join.relation, tables, joined, refs, true);
            if let Some(JoinConstraint::On(expr)) = extract_join_constraint(&join.join_operator) {
                walk_expr(expr, tables, joined, refs);
            }
        }
    }
    if let Some(selection) = &select.selection {
        walk_expr(selection, tables, joined, refs);
    }
    if let Some(having) = &select.having {
        walk_expr(having, tables, joined, refs);
    }
}

fn extract_join_constraint(op: &JoinOperator) -> Option<&JoinConstraint> {
    match op {
        JoinOperator::Join(c)
        | JoinOperator::Inner(c)
        | JoinOperator::Left(c)
        | JoinOperator::LeftOuter(c)
        | JoinOperator::Right(c)
        | JoinOperator::RightOuter(c)
        | JoinOperator::FullOuter(c)
        | JoinOperator::CrossJoin(c)
        | JoinOperator::Semi(c)
        | JoinOperator::LeftSemi(c)
        | JoinOperator::RightSemi(c)
        | JoinOperator::Anti(c)
        | JoinOperator::LeftAnti(c)
        | JoinOperator::RightAnti(c)
        | JoinOperator::StraightJoin(c) => Some(c),
        JoinOperator::AsOf { constraint, .. } => Some(constraint),
        _ => None,
    }
}

fn walk_table_factor(
    factor: &TableFactor,
    tables: &mut BTreeSet<String>,
    joined: &mut BTreeSet<String>,
    refs: &mut QueryRefs,
    is_joined: bool,
) {
    match factor {
        TableFactor::Table { name, .. } => {
            let tname = name
                .0
                .last()
                .map(|part| {
                    part.as_ident()
                        .map(|ident| ident.value.clone())
                        .unwrap_or_else(|| part.to_string())
                })
                .unwrap_or_else(|| name.to_string())
                .trim_matches('"')
                .to_string();
            tables.insert(tname.clone());
            if is_joined {
                joined.insert(tname);
            }
        }
        TableFactor::Derived { subquery, .. } => walk_query(subquery, tables, joined, refs),
        TableFactor::NestedJoin {
            table_with_joins, ..
        } => {
            walk_table_factor(&table_with_joins.relation, tables, joined, refs, is_joined);
            for join in &table_with_joins.joins {
                walk_table_factor(&join.relation, tables, joined, refs, true);
            }
        }
        _ => {}
    }
}

fn walk_expr(
    expr: &Expr,
    tables: &mut BTreeSet<String>,
    joined: &mut BTreeSet<String>,
    refs: &mut QueryRefs,
) {
    match expr {
        Expr::Identifier(ident) => {
            refs.referenced_columns
                .insert(ident.value.to_ascii_lowercase());
        }
        Expr::CompoundIdentifier(parts) => {
            if let Some(last) = parts.last() {
                refs.referenced_columns
                    .insert(last.value.to_ascii_lowercase());
            }
        }
        Expr::BinaryOp { left, op, right } => {
            if matches!(op, BinaryOperator::Divide | BinaryOperator::Modulo) {
                refs.has_division = true;
            }
            walk_expr(left, tables, joined, refs);
            walk_expr(right, tables, joined, refs);
        }
        Expr::UnaryOp { expr, .. } | Expr::Nested(expr) | Expr::Cast { expr, .. } => {
            walk_expr(expr, tables, joined, refs);
        }
        Expr::In {
            expr,
            target,
            negated,
            ..
        } => {
            walk_expr(expr, tables, joined, refs);
            match target {
                InTarget::Subquery(subquery) => {
                    if *negated {
                        refs.has_not_in = true;
                    }
                    walk_query(subquery, tables, joined, refs);
                }
                InTarget::List(list) => {
                    for item in list {
                        walk_expr(item, tables, joined, refs);
                    }
                }
                InTarget::Unnest(unnest) => walk_expr(unnest, tables, joined, refs),
                InTarget::Table { .. } => {}
            }
        }
        Expr::Subquery(subquery) | Expr::Exists { subquery, .. } => {
            walk_query(subquery, tables, joined, refs);
        }
        Expr::Function(func) => {
            let fname = func.name.to_string().to_ascii_uppercase();
            if matches!(
                fname.as_str(),
                "SUM" | "AVG" | "COUNT" | "MIN" | "MAX" | "TOTAL"
            ) {
                refs.has_aggregate = true;
            }
            if let FunctionArguments::List(arg_list) = &func.args {
                for arg in &arg_list.args {
                    if let FunctionArg::Unnamed(FunctionArgExpr::Expr(e))
                    | FunctionArg::Named {
                        arg: FunctionArgExpr::Expr(e),
                        ..
                    } = arg
                    {
                        walk_expr(e, tables, joined, refs);
                    }
                }
            }
        }
        Expr::Case {
            operand,
            conditions,
            else_result,
            ..
        } => {
            if let Some(op) = operand {
                walk_expr(op, tables, joined, refs);
            }
            for branch in conditions {
                walk_expr(&branch.condition, tables, joined, refs);
                walk_expr(&branch.result, tables, joined, refs);
            }
            if let Some(else_expr) = else_result {
                walk_expr(else_expr, tables, joined, refs);
            }
        }
        Expr::Between {
            expr, low, high, ..
        } => {
            walk_expr(expr, tables, joined, refs);
            walk_expr(low, tables, joined, refs);
            walk_expr(high, tables, joined, refs);
        }
        _ => {}
    }
}
