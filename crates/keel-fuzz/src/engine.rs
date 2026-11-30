use crate::error::FuzzError;
use crate::model::{
    AssertionOutcome, FuzzFinding, FuzzOptions, FuzzReport, FuzzSeverity, MutationKind,
    MutationOutcome, QuerySnapshot,
};
use crate::mutate::{QueryRefs, analyze_query, generate_scenarios};
use crate::receipt::render_fuzz_receipt_html;
use crate::sandbox::SandboxSource;
use chrono::Utc;
use rusqlite::{Connection, types::ValueRef};
use std::collections::BTreeMap;

pub fn fuzz_query(opts: &FuzzOptions) -> Result<FuzzReport, FuzzError> {
    let clean_sql = opts.sql.trim().trim_end_matches(';').trim().to_string();
    if clean_sql.is_empty() {
        return Err(FuzzError::config(
            "SQL query is empty",
            "Pass a SQL file or `--query 'SELECT ...'`.",
        ));
    }

    let source = SandboxSource::load(&opts.db, opts.timeout_secs)?;
    let refs = analyze_query(&clean_sql, &source)?;
    let base_conn = source.open_fresh_memory()?;
    let baseline = execute_snapshot(&base_conn, &clean_sql)?;

    let scenarios = generate_scenarios(&refs, &source, &opts.mutations);
    let mut outcomes = Vec::with_capacity(scenarios.len());
    let mut findings = Vec::new();

    for scenario in scenarios {
        let conn = source.open_fresh_memory()?;
        let mut mutation_ok = true;
        for step in &scenario.sql_steps {
            if conn.execute_batch(step).is_err() {
                mutation_ok = false;
                break;
            }
        }
        if !mutation_ok {
            continue;
        }

        let mut scenario_findings = Vec::new();
        let mut assertion_outcomes = Vec::new();
        let (runtime_error, mutated_rows, row_delta, new_null_columns, inflated_sum_columns) =
            match execute_snapshot(&conn, &clean_sql) {
                Ok(mutated) => {
                    let delta = mutated.row_count as i64 - baseline.row_count as i64;
                    let new_nulls = detect_new_null_columns(&baseline, &mutated);
                    let inflated_sums = detect_inflated_sums(&baseline, &mutated);

                    for assertion in &opts.assertions {
                        let outcome = evaluate_assertion(&conn, &clean_sql, assertion);
                        if !outcome.passed {
                            scenario_findings.push(FuzzFinding {
                                code: "FUZZ_ASSERTION_FAILED".to_string(),
                                severity: FuzzSeverity::High,
                                mutation: scenario.mutation,
                                target: scenario.target.clone(),
                                message: format!(
                                    "Assertion `{}` failed under {} ({}): {}",
                                    assertion,
                                    scenario.mutation.as_str(),
                                    scenario.target,
                                    outcome.detail
                                ),
                                fix_hint: "Harden query against this edge-case mutation."
                                    .to_string(),
                            });
                        }
                        assertion_outcomes.push(outcome);
                    }

                    evaluate_invariants(
                        scenario.mutation,
                        &scenario.target,
                        &refs,
                        &baseline,
                        &mutated,
                        &new_nulls,
                        &inflated_sums,
                        &mut scenario_findings,
                    );

                    (
                        None,
                        Some(mutated.row_count),
                        Some(delta),
                        new_nulls,
                        inflated_sums,
                    )
                }
                Err(error) => {
                    let msg = error.to_string();
                    scenario_findings.push(FuzzFinding {
                        code: "FUZZ_RUNTIME_ERROR".to_string(),
                        severity: FuzzSeverity::High,
                        mutation: scenario.mutation,
                        target: scenario.target.clone(),
                        message: format!(
                            "Query crashed under {} ({}): {}",
                            scenario.mutation.as_str(),
                            scenario.target,
                            msg
                        ),
                        fix_hint: "Guard against NULLs, zeros, empty tables, and type edge cases."
                            .to_string(),
                    });
                    (Some(msg), None, None, Vec::new(), Vec::new())
                }
            };

        let findings_count = scenario_findings.len();
        findings.extend(scenario_findings);
        outcomes.push(MutationOutcome {
            mutation: scenario.mutation,
            target: scenario.target,
            description: scenario.description,
            runtime_error,
            mutated_rows,
            row_delta,
            new_null_columns,
            inflated_sum_columns,
            assertions: assertion_outcomes,
            findings_count,
        });
    }

    let high_count = findings
        .iter()
        .filter(|finding| finding.severity == FuzzSeverity::High)
        .count();
    let medium_count = findings
        .iter()
        .filter(|finding| finding.severity == FuzzSeverity::Medium)
        .count();
    let info_count = findings
        .iter()
        .filter(|finding| finding.severity == FuzzSeverity::Info)
        .count();
    let verdict = if high_count > 0 {
        "FAIL"
    } else if medium_count > 0 {
        "WARN"
    } else {
        "PASS"
    }
    .to_string();
    let ok = high_count == 0 && (!opts.strict || medium_count == 0);

    let preview: String = clean_sql
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(160)
        .collect();

    let receipt_path = opts
        .receipt_html
        .as_ref()
        .map(|path| path.display().to_string());

    let report = FuzzReport {
        ok,
        verdict,
        created_at: Utc::now().to_rfc3339(),
        query_label: opts.query_label.clone(),
        query_preview: preview,
        db: opts.db.clone(),
        baseline,
        scenarios_run: outcomes.len(),
        high_count,
        medium_count,
        info_count,
        outcomes,
        findings,
        receipt_path,
    };

    if let Some(path) = &opts.receipt_html {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|source| FuzzError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let html = render_fuzz_receipt_html(&report);
        std::fs::write(path, html).map_err(|source| FuzzError::Io {
            path: path.clone(),
            source,
        })?;
    }

    Ok(report)
}

fn execute_snapshot(conn: &Connection, sql: &str) -> Result<QuerySnapshot, FuzzError> {
    let mut stmt = conn
        .prepare(sql)
        .map_err(|error| FuzzError::db(error.to_string()))?;
    let columns: Vec<String> = stmt
        .column_names()
        .into_iter()
        .map(str::to_string)
        .collect();
    let mut numeric_sums: BTreeMap<String, f64> = BTreeMap::new();
    let mut null_counts: BTreeMap<String, usize> =
        columns.iter().map(|col| (col.clone(), 0usize)).collect();
    let mut row_count = 0usize;

    let mut rows = stmt
        .query([])
        .map_err(|error| FuzzError::db(error.to_string()))?;
    while let Some(row) = rows
        .next()
        .map_err(|error| FuzzError::db(error.to_string()))?
    {
        row_count += 1;
        for (idx, col_name) in columns.iter().enumerate() {
            match row
                .get_ref(idx)
                .map_err(|error| FuzzError::db(error.to_string()))?
            {
                ValueRef::Null => {
                    if let Some(count) = null_counts.get_mut(col_name) {
                        *count += 1;
                    }
                }
                ValueRef::Integer(v) => {
                    *numeric_sums.entry(col_name.clone()).or_insert(0.0) += v as f64;
                }
                ValueRef::Real(v) if v.is_finite() => {
                    *numeric_sums.entry(col_name.clone()).or_insert(0.0) += v;
                }
                _ => {}
            }
        }
    }

    Ok(QuerySnapshot {
        row_count,
        columns,
        numeric_sums,
        null_counts,
    })
}

fn evaluate_assertion(conn: &Connection, sql: &str, expression: &str) -> AssertionOutcome {
    let wrapped =
        format!("SELECT CASE WHEN ({expression}) THEN 1 ELSE 0 END FROM ({sql}) AS __keel_fuzz_q");
    match conn.query_row(&wrapped, [], |row| row.get::<_, i64>(0)) {
        Ok(1) => AssertionOutcome {
            expression: expression.to_string(),
            passed: true,
            detail: "passed".to_string(),
        },
        Ok(_) => AssertionOutcome {
            expression: expression.to_string(),
            passed: false,
            detail: "evaluated false".to_string(),
        },
        Err(error) => AssertionOutcome {
            expression: expression.to_string(),
            passed: false,
            detail: format!("assertion SQL error: {error}"),
        },
    }
}

fn detect_new_null_columns(baseline: &QuerySnapshot, mutated: &QuerySnapshot) -> Vec<String> {
    let mut out = Vec::new();
    for (col, &mut_nulls) in &mutated.null_counts {
        let base_nulls = baseline.null_counts.get(col).copied().unwrap_or(0);
        if mut_nulls > base_nulls {
            out.push(col.clone());
        }
    }
    out
}

fn detect_inflated_sums(baseline: &QuerySnapshot, mutated: &QuerySnapshot) -> Vec<String> {
    let mut out = Vec::new();
    for (col, &base_sum) in &baseline.numeric_sums {
        if base_sum.abs() < f64::EPSILON {
            continue;
        }
        if let Some(&mut_sum) = mutated.numeric_sums.get(col)
            && mut_sum > base_sum * 1.01
        {
            out.push(col.clone());
        }
    }
    out
}

#[expect(
    clippy::too_many_arguments,
    reason = "Invariant checks compare query metadata, baseline/mutated snapshots, and append findings"
)]
fn evaluate_invariants(
    mutation: MutationKind,
    target: &str,
    refs: &QueryRefs,
    baseline: &QuerySnapshot,
    mutated: &QuerySnapshot,
    new_nulls: &[String],
    inflated_sums: &[String],
    findings: &mut Vec<FuzzFinding>,
) {
    match mutation {
        MutationKind::NullInjection => {
            if baseline.row_count > 0 && mutated.row_count == 0 {
                findings.push(FuzzFinding {
                    code: "FUZZ_NULL_COLLAPSE".to_string(),
                    severity: FuzzSeverity::High,
                    mutation,
                    target: target.to_string(),
                    message: format!(
                        "Injecting a single NULL into {target} collapsed query output from {} rows to 0 rows.",
                        baseline.row_count
                    ),
                    fix_hint:
                        "Replace NOT IN (SELECT ...) with NOT EXISTS or add WHERE col IS NOT NULL inside the subquery."
                            .to_string(),
                });
            }
        }
        MutationKind::DuplicateJoinKey => {
            let is_joined = !refs.joined_tables.is_empty();
            if is_joined && !inflated_sums.is_empty() {
                findings.push(FuzzFinding {
                    code: "FUZZ_FANOUT_INFLATION".to_string(),
                    severity: FuzzSeverity::High,
                    mutation,
                    target: target.to_string(),
                    message: format!(
                        "Duplicating a row in joined table {target} inflated numeric outputs ({}) — potential 1:N join fanout bug.",
                        inflated_sums.join(", ")
                    ),
                    fix_hint: format!(
                        "Pre-aggregate or deduplicate `{target}` to 1 row per join key in a CTE before joining."
                    ),
                });
            }
        }
        MutationKind::EmptyTable => {
            if baseline.row_count > 0
                && mutated.row_count == 0
                && refs.referenced_tables.len() >= 2
                && refs.has_inner_join
            {
                findings.push(FuzzFinding {
                    code: "FUZZ_EMPTY_JOIN_COLLAPSE".to_string(),
                    severity: FuzzSeverity::Medium,
                    mutation,
                    target: target.to_string(),
                    message: format!(
                        "Emptying `{target}` collapsed a multi-table INNER JOIN query from {} rows to 0 rows.",
                        baseline.row_count
                    ),
                    fix_hint: format!(
                        "Use LEFT JOIN `{target}` if entities should still appear when `{target}` has no rows."
                    ),
                });
            }
            if !new_nulls.is_empty() && refs.has_aggregate {
                findings.push(FuzzFinding {
                    code: "FUZZ_NULL_METRIC".to_string(),
                    severity: FuzzSeverity::Medium,
                    mutation,
                    target: target.to_string(),
                    message: format!(
                        "Emptying `{target}` caused aggregate columns ({}) to return NULL.",
                        new_nulls.join(", ")
                    ),
                    fix_hint: "Wrap aggregate expressions with COALESCE(..., 0).".to_string(),
                });
            }
        }
        MutationKind::ZeroAndNegativeValues => {
            if refs.has_division && !new_nulls.is_empty() {
                findings.push(FuzzFinding {
                    code: "FUZZ_DIV_ZERO_NULL".to_string(),
                    severity: FuzzSeverity::High,
                    mutation,
                    target: target.to_string(),
                    message: format!(
                        "Injecting 0 into {target} produced NULL division results in columns ({}).",
                        new_nulls.join(", ")
                    ),
                    fix_hint:
                        "Guard denominators explicitly with COALESCE(num * 1.0 / NULLIF(denom, 0), 0.0)."
                            .to_string(),
                });
            }
        }
        MutationKind::CaseAndWhitespaceDrift => {
            let sum_dropped = baseline.numeric_sums.iter().any(|(col, &base_sum)| {
                base_sum > 0.0
                    && mutated
                        .numeric_sums
                        .get(col)
                        .is_some_and(|&mut_sum| mut_sum < base_sum * 0.999)
            });
            if baseline.row_count > 0 && (mutated.row_count < baseline.row_count || sum_dropped) {
                findings.push(FuzzFinding {
                    code: "FUZZ_CASE_WHITESPACE_SENSITIVE".to_string(),
                    severity: FuzzSeverity::Medium,
                    mutation,
                    target: target.to_string(),
                    message: format!(
                        "Case, whitespace, or leading-zero drift on {target} dropped matched rows or totals (rows {} -> {}).",
                        baseline.row_count, mutated.row_count
                    ),
                    fix_hint:
                        "Normalize text predicates/joins with LOWER(TRIM(col)) or LTRIM(TRIM(col), '0')."
                            .to_string(),
                });
            }
        }
        MutationKind::AllNullColumn => {
            if refs.has_aggregate && mutated.row_count > 0 && !new_nulls.is_empty() {
                findings.push(FuzzFinding {
                    code: "FUZZ_ALL_NULL_METRIC".to_string(),
                    severity: FuzzSeverity::Medium,
                    mutation,
                    target: target.to_string(),
                    message: format!(
                        "All-NULL values in {target} leaked NULL into aggregate output columns ({}).",
                        new_nulls.join(", ")
                    ),
                    fix_hint: "Wrap nullable aggregates with COALESCE(..., 0).".to_string(),
                });
            }
        }
    }
}
