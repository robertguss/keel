use std::ffi::OsString;

pub struct EngineSpec {
    pub verb: &'static str,
    pub legacy_name: &'static str,
    pub role: &'static str,
    pub is_pack: bool,
    pub clap_command: fn() -> clap::Command,
    pub run: fn(Vec<OsString>) -> i32,
}

pub fn engines() -> Vec<EngineSpec> {
    let specs = vec![
        EngineSpec {
            verb: "data",
            legacy_name: "datakeel",
            role: "ODCS contracts, validation, quarantine, diff, codegen",
            is_pack: false,
            clap_command: datakeel::clap_command,
            run: |args| datakeel::run_from_args(args),
        },
        EngineSpec {
            verb: "sql",
            legacy_name: "sqlkeel",
            role: "offline SQL semantic lint, lineage, schema grounding",
            is_pack: false,
            clap_command: sqlkeel::clap_command,
            run: |args| sqlkeel::run_from_args(args),
        },
        EngineSpec {
            verb: "load",
            legacy_name: "loadkeel",
            role: "bulk-load files into PostgreSQL with COPY upserts",
            is_pack: false,
            clap_command: loadkeel::clap_command,
            run: |args| loadkeel::run_from_args(args),
        },
        EngineSpec {
            verb: "fetch",
            legacy_name: "fetchkeel",
            role: "paginated REST extraction to JSONL with watermarks",
            is_pack: false,
            clap_command: fetchkeel::clap_command,
            run: |args| fetchkeel::run_from_args(args),
        },
        EngineSpec {
            verb: "run",
            legacy_name: "runkeel",
            role: "parallel pipeline waves, retries, resume, audit logs",
            is_pack: false,
            clap_command: runkeel::clap_command,
            run: |args| runkeel::run_from_args(args),
        },
        EngineSpec {
            verb: "stat",
            legacy_name: "statkeel",
            role: "data profiles, join health, SQL trust audits, comparison",
            is_pack: false,
            clap_command: statkeel::clap_command,
            run: |args| statkeel::run_from_args(args),
        },
        EngineSpec {
            verb: "map",
            legacy_name: "mapkeel",
            role: "schema maps, ER docs, implicit joins, schema diffs",
            is_pack: false,
            clap_command: mapkeel::clap_command,
            run: |args| mapkeel::run_from_args(args),
        },
        EngineSpec {
            verb: "pg",
            legacy_name: "pgkeel",
            role: "SQLite, MySQL, and file migration into PostgreSQL",
            is_pack: false,
            clap_command: pgkeel::clap_command,
            run: |args| pgkeel::run_from_args(args),
        },
        EngineSpec {
            verb: "lite",
            legacy_name: "litekeel",
            role: "SQLite ingest, transforms, analysis, FTS5 search",
            is_pack: false,
            clap_command: litekeel::clap_command,
            run: |args| litekeel::run_from_args(args),
        },
        EngineSpec {
            verb: "mask",
            legacy_name: "maskkeel",
            role: "deterministic PII masking with verification receipts",
            is_pack: false,
            clap_command: maskkeel::clap_command,
            run: |args| maskkeel::run_from_args(args),
        },
        EngineSpec {
            verb: "sheet",
            legacy_name: "sheetkeel",
            role: "spreadsheet inspection, normalization, export, diff",
            is_pack: false,
            clap_command: sheetkeel::clap_command,
            run: |args| sheetkeel::run_from_args(args),
        },
        EngineSpec {
            verb: "audit",
            legacy_name: "auditkeel",
            role: "proof-carrying SQL analysis audits and receipts",
            is_pack: false,
            clap_command: auditkeel::clap_command,
            run: |args| auditkeel::run_from_args(args),
        },
        EngineSpec {
            verb: "score",
            legacy_name: "scorekeel",
            role: "LightGBM scoring with exact TreeSHAP attribution",
            is_pack: false,
            clap_command: scorekeel::clap_command,
            run: |args| scorekeel::run_from_args(args),
        },
        EngineSpec {
            verb: "drift",
            legacy_name: "driftkeel",
            role: "ML feature, prediction, and concept drift gates",
            is_pack: false,
            clap_command: driftkeel::clap_command,
            run: |args| driftkeel::run_from_args(args),
        },
        EngineSpec {
            verb: "eval",
            legacy_name: "evalkeel",
            role: "ML evaluation, calibration, coverage, fairness cards",
            is_pack: false,
            clap_command: evalkeel::clap_command,
            run: |args| evalkeel::run_from_args(args),
        },
        EngineSpec {
            verb: "text",
            legacy_name: "textkeel",
            role: "local zero-PII text classification and attribution",
            is_pack: false,
            clap_command: textkeel::clap_command,
            run: |args| textkeel::run_from_args(args),
        },
        EngineSpec {
            verb: "fea",
            legacy_name: "feakeel",
            role: "point-in-time feature compilation and leakage lint",
            is_pack: false,
            clap_command: feakeel::clap_command,
            run: |args| feakeel::run_from_args(args),
        },
    ];
    #[cfg(feature = "pack-canvas")]
    let specs = {
        let mut specs = specs;
        specs.push(EngineSpec {
            verb: "canvas",
            legacy_name: "dapkeel",
            role: "Canvas Data 2 synchronization and schema export pack",
            is_pack: true,
            clap_command: dapkeel::clap_command,
            run: |args| dapkeel::run_from_args(args),
        });
        specs
    };
    specs
}

pub fn core_engines() -> Vec<EngineSpec> {
    engines()
        .into_iter()
        .filter(|engine| !engine.is_pack)
        .collect()
}

pub fn find_engine(name: &str) -> Option<EngineSpec> {
    engines()
        .into_iter()
        .find(|engine| engine.verb == name || engine.legacy_name == name)
}

pub fn find_dispatch_engine(name: &str) -> Option<EngineSpec> {
    engines().into_iter().find(|engine| {
        if engine.is_pack {
            engine.legacy_name == name
        } else {
            engine.verb == name || engine.legacy_name == name
        }
    })
}

pub fn find_legacy(name: &str) -> Option<EngineSpec> {
    engines()
        .into_iter()
        .find(|engine| engine.legacy_name == name)
}
