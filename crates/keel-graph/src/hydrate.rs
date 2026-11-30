use crate::config::{ProjectConfig, config_path, find_project_root, graph_path};
use crate::error::GraphError;
use crate::model::{DataGraph, NormalizationTransform, NormalizationWarning};
use indexmap::IndexMap;
use maskkeel::config::{MaskConfig, ScannedColumn};
use maskkeel::engine::MaskStrategy;
use sqlkeel::schema::{ColumnSchema, SchemaCatalog, TableSchema};
use sqlparser::ast::{
    BinaryOperator, Expr, JoinConstraint, JoinOperator, Query, Select, SetExpr, Statement,
    TableFactor,
};
use sqlparser::dialect::{PostgreSqlDialect, SQLiteDialect};
use sqlparser::parser::Parser;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct ProjectContext {
    pub root: PathBuf,
    pub config: Option<ProjectConfig>,
    pub graph: Option<DataGraph>,
}

impl ProjectContext {
    pub fn db_url(&self) -> Option<&str> {
        self.config
            .as_ref()
            .map(|config| config.database.url.as_str())
    }

    pub fn rules_file(&self) -> Option<PathBuf> {
        let embedded = self.root.join(".keel").join("rules.toml");
        if embedded.is_file() {
            return Some(embedded);
        }
        self.graph.as_ref().and_then(|graph| {
            graph
                .artifacts
                .rules
                .iter()
                .map(|rule| self.root.join(rule))
                .find(|path| path.is_file())
        })
    }

    pub fn mask_config_file(&self) -> Option<PathBuf> {
        let path = self.root.join(".keel").join("mask.toml");
        path.is_file().then_some(path)
    }

    pub fn discover(cwd: &Path) -> Result<Option<Self>, GraphError> {
        let Some(root) = find_project_root(cwd) else {
            return Ok(None);
        };
        let keel_config = config_path(&root);
        let config_file = if keel_config.is_file() {
            keel_config
        } else {
            root.join("keel.toml")
        };
        let config = if config_file.is_file() {
            Some(ProjectConfig::load(&config_file)?)
        } else {
            None
        };
        let graph_file = graph_path(&root);
        let graph = if graph_file.is_file() {
            Some(DataGraph::load(&graph_file)?)
        } else {
            None
        };
        Ok(Some(Self {
            root,
            config,
            graph,
        }))
    }
}

pub fn resolve_project_db(cwd: &Path) -> Option<String> {
    ProjectContext::discover(cwd)
        .ok()
        .flatten()
        .and_then(|context| context.config)
        .map(|config| config.database.url)
}

impl DataGraph {
    pub fn to_sql_catalog(&self) -> SchemaCatalog {
        let mut catalog = SchemaCatalog::default();
        for table in &self.tables {
            let columns = table
                .columns
                .iter()
                .map(|column| {
                    (
                        column.name.to_ascii_lowercase(),
                        ColumnSchema {
                            name: column.name.clone(),
                            data_type: column.data_type.clone(),
                            nullable: column.nullable,
                            primary_key: column.is_primary_key,
                        },
                    )
                })
                .collect::<IndexMap<_, _>>();
            catalog.insert_table(TableSchema {
                name: table.name.clone(),
                schema_name: if table.schema.is_empty() {
                    None
                } else {
                    Some(table.schema.clone())
                },
                source: ".keel/graph.json".to_string(),
                columns,
            });
        }
        catalog
    }

    pub fn to_mask_config(&self) -> MaskConfig {
        let mut config = MaskConfig::default();
        for column in &self.pii_columns {
            let strategy = parse_mask_strategy(&column.strategy).unwrap_or(MaskStrategy::Keep);
            config
                .tables
                .entry(column.table.clone())
                .or_default()
                .insert(column.column.clone(), strategy);
        }
        config
    }

    pub fn render_mask_toml(&self) -> String {
        let detections = self
            .pii_columns
            .iter()
            .map(|column| ScannedColumn {
                table: column.table.clone(),
                column: column.column.clone(),
                pii_type: column.pii_type.clone(),
                recommended_strategy: parse_mask_strategy(&column.strategy)
                    .unwrap_or(MaskStrategy::Keep),
                confidence: column.confidence.clone(),
                reason: column.reason.clone(),
            })
            .collect::<Vec<_>>();
        maskkeel::config::render_mask_toml(&detections)
    }

    pub fn primary_key_for(&self, table: &str) -> Vec<String> {
        let needle = table.to_ascii_lowercase();
        self.tables
            .iter()
            .find(|candidate| {
                candidate.qualified_name.eq_ignore_ascii_case(table)
                    || candidate.name.eq_ignore_ascii_case(table)
                    || candidate
                        .qualified_name
                        .rsplit_once('.')
                        .is_some_and(|(_, bare)| bare.eq_ignore_ascii_case(&needle))
            })
            .map(|candidate| candidate.primary_key.clone())
            .unwrap_or_default()
    }

    pub fn check_sql_normalization_hints(&self, sql: &str) -> Vec<NormalizationWarning> {
        let postgres = PostgreSqlDialect {};
        let statements = Parser::parse_sql(&postgres, sql).or_else(|_| {
            let sqlite = SQLiteDialect {};
            Parser::parse_sql(&sqlite, sql)
        });
        let Ok(statements) = statements else {
            return Vec::new();
        };
        let mut aliases = HashMap::new();
        let mut comparisons = Vec::new();
        for statement in &statements {
            if let Statement::Query(query) = statement {
                inspect_query(query, &mut aliases, &mut comparisons);
            }
        }
        let mut emitted = BTreeSet::new();
        let mut warnings = Vec::new();
        for (left, right) in comparisons {
            for edge in self
                .inferred_fks
                .iter()
                .filter(|edge| edge.normalization.is_some())
            {
                if !comparison_matches_edge(&left, &right, edge, &aliases) {
                    continue;
                }
                let key = (
                    edge.from_table.clone(),
                    edge.from_column.clone(),
                    edge.to_table.clone(),
                    edge.to_column.clone(),
                );
                if !emitted.insert(key) {
                    continue;
                }
                let normalization = edge
                    .normalization
                    .clone()
                    .unwrap_or_else(|| NormalizationTransform::Custom("unknown".to_string()));
                warnings.push(NormalizationWarning {
                    from_table: edge.from_table.clone(),
                    from_column: edge.from_column.clone(),
                    to_table: edge.to_table.clone(),
                    to_column: edge.to_column.clone(),
                    normalization: normalization.clone(),
                    message: format!(
                        "Join compares {}.{} directly to {}.{} but graph inference requires {} normalization.",
                        edge.from_table,
                        edge.from_column,
                        edge.to_table,
                        edge.to_column,
                        normalization.as_str()
                    ),
                    fix_hint: edge.sql_join_hint.clone(),
                });
            }
        }
        warnings
    }
}

fn parse_mask_strategy(raw: &str) -> Option<MaskStrategy> {
    match raw {
        "name" => Some(MaskStrategy::Name),
        "first_name" => Some(MaskStrategy::FirstName),
        "last_name" => Some(MaskStrategy::LastName),
        "email" => Some(MaskStrategy::Email),
        "phone" => Some(MaskStrategy::Phone),
        "ssn" => Some(MaskStrategy::Ssn),
        "id" => Some(MaskStrategy::Id),
        "int_id" => Some(MaskStrategy::IntId),
        "address" => Some(MaskStrategy::Address),
        "date_shift" => Some(MaskStrategy::DateShift),
        "ip" => Some(MaskStrategy::Ip),
        "hash" => Some(MaskStrategy::Hash),
        "text_redact" => Some(MaskStrategy::TextRedact),
        "redact" => Some(MaskStrategy::Redact),
        "null" => Some(MaskStrategy::Null),
        "keep" => Some(MaskStrategy::Keep),
        _ => None,
    }
}

#[derive(Debug, Clone)]
struct ColumnRef {
    table: Option<String>,
    column: String,
}

fn inspect_query(
    query: &Query,
    aliases: &mut HashMap<String, String>,
    comparisons: &mut Vec<(ColumnRef, ColumnRef)>,
) {
    if let Some(with) = &query.with {
        for cte in &with.cte_tables {
            inspect_query(&cte.query, aliases, comparisons);
        }
    }
    inspect_set_expr(&query.body, aliases, comparisons);
}

fn inspect_set_expr(
    body: &SetExpr,
    aliases: &mut HashMap<String, String>,
    comparisons: &mut Vec<(ColumnRef, ColumnRef)>,
) {
    match body {
        SetExpr::Select(select) => inspect_select(select, aliases, comparisons),
        SetExpr::Query(query) => inspect_query(query, aliases, comparisons),
        SetExpr::SetOperation { left, right, .. } => {
            inspect_set_expr(left, aliases, comparisons);
            inspect_set_expr(right, aliases, comparisons);
        }
        _ => {}
    }
}

fn inspect_select(
    select: &Select,
    aliases: &mut HashMap<String, String>,
    comparisons: &mut Vec<(ColumnRef, ColumnRef)>,
) {
    let mut local_aliases = aliases.clone();
    for table in &select.from {
        collect_table_alias(&table.relation, &mut local_aliases);
        for join in &table.joins {
            collect_table_alias(&join.relation, &mut local_aliases);
            if let Some(JoinConstraint::On(expr)) = join_constraint(&join.join_operator) {
                collect_comparisons(expr, comparisons);
            }
        }
    }
    if let Some(selection) = &select.selection {
        collect_comparisons(selection, comparisons);
    }
    aliases.extend(local_aliases);
}

fn join_constraint(operator: &JoinOperator) -> Option<&JoinConstraint> {
    match operator {
        JoinOperator::Join(constraint)
        | JoinOperator::Inner(constraint)
        | JoinOperator::Left(constraint)
        | JoinOperator::LeftOuter(constraint)
        | JoinOperator::Right(constraint)
        | JoinOperator::RightOuter(constraint)
        | JoinOperator::FullOuter(constraint)
        | JoinOperator::CrossJoin(constraint)
        | JoinOperator::Semi(constraint)
        | JoinOperator::LeftSemi(constraint)
        | JoinOperator::RightSemi(constraint)
        | JoinOperator::Anti(constraint)
        | JoinOperator::LeftAnti(constraint)
        | JoinOperator::RightAnti(constraint)
        | JoinOperator::StraightJoin(constraint) => Some(constraint),
        JoinOperator::AsOf { constraint, .. } => Some(constraint),
        _ => None,
    }
}

fn collect_table_alias(relation: &TableFactor, aliases: &mut HashMap<String, String>) {
    if let TableFactor::Table { name, alias, .. } = relation {
        let table = name
            .0
            .last()
            .map(|part| {
                part.as_ident()
                    .map(|ident| ident.value.clone())
                    .unwrap_or_else(|| part.to_string())
            })
            .unwrap_or_else(|| name.to_string())
            .trim_matches('"')
            .to_ascii_lowercase();
        if let Some(alias) = alias {
            aliases.insert(alias.name.value.to_ascii_lowercase(), table.clone());
        }
        aliases.entry(table.clone()).or_insert(table);
    }
}

fn collect_comparisons(expr: &Expr, comparisons: &mut Vec<(ColumnRef, ColumnRef)>) {
    if let Expr::Nested(inner) = expr {
        collect_comparisons(inner, comparisons);
        return;
    }
    if let Expr::BinaryOp { left, op, right } = expr {
        if *op == BinaryOperator::Eq
            && let Some(left_column) = direct_column_ref(left)
            && let Some(right_column) = direct_column_ref(right)
        {
            comparisons.push((left_column, right_column));
        }
        collect_comparisons(left, comparisons);
        collect_comparisons(right, comparisons);
    }
}

fn direct_column_ref(expr: &Expr) -> Option<ColumnRef> {
    match expr {
        Expr::CompoundIdentifier(parts) => {
            let column = parts.last()?.value.to_ascii_lowercase();
            let table = if parts.len() >= 2 {
                parts
                    .get(parts.len() - 2)
                    .map(|part| part.value.to_ascii_lowercase())
            } else {
                None
            };
            Some(ColumnRef { table, column })
        }
        Expr::Identifier(identifier) => Some(ColumnRef {
            table: None,
            column: identifier.value.to_ascii_lowercase(),
        }),
        _ => None,
    }
}

fn comparison_matches_edge(
    left: &ColumnRef,
    right: &ColumnRef,
    edge: &crate::model::GraphInferredEdge,
    aliases: &HashMap<String, String>,
) -> bool {
    endpoint_matches(left, &edge.from_table, &edge.from_column, aliases)
        && endpoint_matches(right, &edge.to_table, &edge.to_column, aliases)
        || endpoint_matches(left, &edge.to_table, &edge.to_column, aliases)
            && endpoint_matches(right, &edge.from_table, &edge.from_column, aliases)
}

fn endpoint_matches(
    reference: &ColumnRef,
    table: &str,
    column: &str,
    aliases: &HashMap<String, String>,
) -> bool {
    if !reference.column.eq_ignore_ascii_case(column) {
        return false;
    }
    let Some(reference_table) = reference.table.as_deref() else {
        return true;
    };
    let resolved = aliases
        .get(&reference_table.to_ascii_lowercase())
        .map(String::as_str)
        .unwrap_or(reference_table);
    resolved.eq_ignore_ascii_case(table)
}
