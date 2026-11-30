pub mod error;
mod graph_rel;
mod mask_plan;
pub mod model;
pub mod receipt;
mod select;
mod source;
pub mod verify;

pub use error::TwinError;
pub use model::{
    AroundTarget, EdgeCaseStats, OrphanEdgeCheck, TableTwinSummary, TwinLeakDetail, TwinMode,
    TwinOptions, TwinReport, TwinVerifyReport,
};
pub use receipt::render_twin_receipt_html;
pub use verify::verify_twin;

use chrono::Utc;
use graph_rel::{build_edges, topo_sort_tables};
use keel_graph::{BuildOptions, build_graph};
use mask_plan::{MaskPlan, mask_cell};
use maskkeel::engine::{MaskEngine, MaskStrategy};
use select::select_rows;
use source::{
    CellValue, LoadedDatabase, TableSchemaDef, load_source_database, load_sqlite_database,
    validate_target_path, write_sqlite_twin,
};
use std::collections::BTreeMap;
use std::path::Path;
use verify::verify_twin_databases;

pub fn create_twin(opts: &TwinOptions) -> Result<TwinReport, TwinError> {
    if let Some(pct) = opts.sample_pct
        && (!(0.0..=100.0).contains(&pct) || pct <= 0.0)
    {
        return Err(TwinError::config(
            format!("Invalid --sample percentage `{pct}`"),
            "Provide a value strictly greater than 0 and at most 100 (e.g. `--sample 10`).",
        ));
    }

    let out_path = validate_target_path(&opts.source, &opts.output)?;
    let source_db =
        load_source_database(&opts.source, &opts.include_schemas, &opts.exclude_schemas)?;

    let graph = match &opts.graph {
        Some(existing) => existing.clone(),
        None => {
            let build_opts = BuildOptions {
                include_schemas: opts.include_schemas.clone(),
                exclude_schemas: opts.exclude_schemas.clone(),
                timeout_secs: opts.timeout_secs,
                ..BuildOptions::default()
            };
            build_graph(&opts.source, Path::new("."), &build_opts)?
        }
    };

    let known_tables: Vec<String> = source_db.tables.keys().cloned().collect();
    let edges = build_edges(&graph, &known_tables);
    let ordered_tables = topo_sort_tables(&known_tables, &edges);

    let selection = select_rows(&source_db, &edges, opts)?;
    let mask_plan = MaskPlan::build(
        &source_db,
        &edges,
        Some(&graph),
        opts.mask_config.as_ref(),
        opts.auto_mask,
    );

    let email_domain = opts.email_domain.as_deref().or_else(|| {
        opts.mask_config
            .as_ref()
            .and_then(|cfg| cfg.email_domain.as_deref())
    });
    let date_shift_days = opts
        .date_shift_days
        .or_else(|| {
            opts.mask_config
                .as_ref()
                .and_then(|cfg| cfg.date_shift_days)
        })
        .unwrap_or(30);
    let engine = MaskEngine::new(&opts.salt, email_domain, date_shift_days);

    let mut schemas: BTreeMap<String, TableSchemaDef> = BTreeMap::new();
    let mut masked_rows_by_table: BTreeMap<String, Vec<Vec<CellValue>>> = BTreeMap::new();
    let mut table_summaries = Vec::new();
    let mut source_rows_total = 0usize;
    let mut twin_rows_total = 0usize;

    for table_name in &ordered_tables {
        let Some(table) = source_db.tables.get(table_name) else {
            continue;
        };
        schemas.insert(table_name.clone(), table.schema.clone());
        let picked = selection
            .selected_rows
            .get(table_name)
            .cloned()
            .unwrap_or_default();
        let strategies: Vec<MaskStrategy> = table
            .schema
            .columns
            .iter()
            .map(|col| mask_plan.strategy_for(table_name, &col.name))
            .collect();
        let masked_columns: Vec<String> = table
            .schema
            .columns
            .iter()
            .zip(strategies.iter())
            .filter(|(_, strat)| **strat != MaskStrategy::Keep)
            .map(|(col, strat)| format!("{}:{}", col.name, strat.as_str()))
            .collect();
        let propagated = mask_plan
            .propagated_columns
            .get(table_name)
            .cloned()
            .unwrap_or_default();

        let mut masked_rows = Vec::with_capacity(picked.len());
        for row_idx in &picked {
            if let Some(row) = table.rows.get(*row_idx) {
                let masked_row: Vec<CellValue> = row
                    .iter()
                    .enumerate()
                    .map(|(col_idx, cell)| {
                        let col = &table.schema.columns[col_idx];
                        let strat = strategies[col_idx];
                        mask_cell(cell, col, strat, &engine)
                    })
                    .collect();
                masked_rows.push(masked_row);
            }
        }

        source_rows_total += table.rows.len();
        twin_rows_total += masked_rows.len();
        let edge_case_rows = selection
            .edge_cases_by_table
            .get(table_name)
            .map_or(0, |stats| stats.total_edge_case_rows);

        table_summaries.push(TableTwinSummary {
            table: table_name.clone(),
            source_rows: table.rows.len(),
            twin_rows: masked_rows.len(),
            edge_case_rows,
            masked_columns,
            propagated_fk_masked_columns: propagated,
        });
        masked_rows_by_table.insert(table_name.clone(), masked_rows);
    }

    write_sqlite_twin(
        &out_path,
        &ordered_tables,
        &schemas,
        &masked_rows_by_table,
        &source_db.index_ddls,
    )?;

    let verification = if opts.verify {
        let twin_db: LoadedDatabase = load_sqlite_database(&out_path.display().to_string())?;
        Some(verify_twin_databases(
            &source_db, &twin_db, &edges, &mask_plan,
        ))
    } else {
        None
    };

    let ok = verification.as_ref().is_none_or(|report| report.ok);
    let receipt_path = opts
        .receipt_html
        .as_ref()
        .map(|path| path.display().to_string());
    let mode = opts.mode();
    let report = TwinReport {
        ok,
        created_at: Utc::now().to_rfc3339(),
        mode,
        source: opts.source.clone(),
        output: out_path.display().to_string(),
        source_engine: source_db.engine,
        output_engine: "sqlite".to_string(),
        salt_fingerprint: engine.salt_fingerprint(),
        seed: opts.seed,
        graph_hydrated: opts.graph_hydrated,
        mask_config_hydrated: opts.mask_config_hydrated,
        around: opts.around.clone(),
        hops: (mode == TwinMode::Around).then_some(opts.hops),
        peers: (mode == TwinMode::Around).then_some(opts.peers),
        tables_total: table_summaries.len(),
        source_rows_total,
        twin_rows_total,
        edge_cases: selection.total_edge_cases,
        tables: table_summaries,
        verification,
        receipt_path,
    };

    if let Some(path) = &opts.receipt_html {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|source| TwinError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let html = render_twin_receipt_html(&report);
        std::fs::write(path, html).map_err(|source| TwinError::Io {
            path: path.clone(),
            source,
        })?;
    }

    Ok(report)
}
