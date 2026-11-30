use crate::builtin::emit_payload;
use crate::cmdutil::{emit_error, resolve_input_path};
use keel_core::cli::OutputFormat;
use keel_train::{TrainObjective, TrainOptions, train_model};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug, Default)]
struct TrainCliArgs {
    positionals: Vec<String>,
    values: HashMap<String, String>,
    drop_columns: Vec<String>,
    flags: HashSet<String>,
}

pub fn train_command(args: &[OsString], format: OutputFormat) -> i32 {
    if args
        .first()
        .is_some_and(|first| matches!(first.to_string_lossy().as_ref(), "--help" | "-h"))
    {
        print_train_help();
        return keel_core::envelope::EXIT_OK;
    }

    let parsed = match parse_train_args(args) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    if parsed.flags.contains("help") {
        print_train_help();
        return keel_core::envelope::EXIT_OK;
    }

    let base = parsed
        .values
        .get("dir")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));

    let Some(input_raw) = parsed.positionals.first() else {
        return emit_error(
            format,
            "E_USAGE",
            "usage: keel train <DATA.csv|jsonl|parquet> --target <COL> --out <MODEL.txt> [--objective binary|regression]",
        );
    };
    let Some(target) = parsed.values.get("target").cloned() else {
        return emit_error(format, "E_USAGE", "missing required --target <COLUMN>");
    };
    let out_raw = parsed
        .values
        .get("out")
        .cloned()
        .unwrap_or_else(|| "model.txt".to_string());

    let objective = match parsed.values.get("objective") {
        Some(raw) => match TrainObjective::parse(raw) {
            Some(obj) => obj,
            None => {
                return emit_error(
                    format,
                    "E_USAGE",
                    &format!("invalid --objective `{raw}` (use `binary` or `regression`)"),
                );
            }
        },
        None => TrainObjective::Binary,
    };

    let mut opts = TrainOptions::new(
        resolve_input_path(input_raw, &base),
        target,
        resolve_input_path(&out_raw, &base),
    );
    opts.objective = objective;
    opts.drop_columns = parsed.drop_columns;
    opts.valid_input = parsed
        .values
        .get("valid")
        .map(|raw| resolve_input_path(raw, &base));
    opts.receipt_html = parsed
        .values
        .get("receipt")
        .or_else(|| parsed.values.get("html"))
        .map(|raw| resolve_input_path(raw, &base));

    if let Some(raw) = parsed.values.get("trees") {
        match raw.parse::<usize>() {
            Ok(v) => opts.num_trees = v,
            Err(_) => return emit_error(format, "E_USAGE", "invalid integer for --trees"),
        }
    }
    if let Some(raw) = parsed.values.get("lr") {
        match raw.parse::<f64>() {
            Ok(v) => opts.learning_rate = v,
            Err(_) => return emit_error(format, "E_USAGE", "invalid float for --lr"),
        }
    }
    if let Some(raw) = parsed.values.get("max-depth") {
        match raw.parse::<usize>() {
            Ok(v) => opts.max_depth = v,
            Err(_) => return emit_error(format, "E_USAGE", "invalid integer for --max-depth"),
        }
    }
    if let Some(raw) = parsed.values.get("num-leaves") {
        match raw.parse::<usize>() {
            Ok(v) => opts.num_leaves = v,
            Err(_) => return emit_error(format, "E_USAGE", "invalid integer for --num-leaves"),
        }
    }
    if let Some(raw) = parsed.values.get("min-child-samples") {
        match raw.parse::<usize>() {
            Ok(v) => opts.min_child_samples = v,
            Err(_) => {
                return emit_error(format, "E_USAGE", "invalid integer for --min-child-samples");
            }
        }
    }
    if let Some(raw) = parsed.values.get("l2-reg") {
        match raw.parse::<f64>() {
            Ok(v) => opts.l2_reg = v,
            Err(_) => return emit_error(format, "E_USAGE", "invalid float for --l2-reg"),
        }
    }
    if let Some(raw) = parsed.values.get("valid-split") {
        match raw.parse::<f64>() {
            Ok(v) => opts.valid_split = v,
            Err(_) => return emit_error(format, "E_USAGE", "invalid float for --valid-split"),
        }
    }
    if let Some(raw) = parsed.values.get("early-stopping") {
        match raw.parse::<usize>() {
            Ok(v) => opts.early_stopping = Some(v),
            Err(_) => return emit_error(format, "E_USAGE", "invalid integer for --early-stopping"),
        }
    }
    if let Some(raw) = parsed.values.get("seed") {
        match raw.parse::<u64>() {
            Ok(v) => opts.seed = v,
            Err(_) => return emit_error(format, "E_USAGE", "invalid integer for --seed"),
        }
    }

    match train_model(&opts) {
        Ok(report) => {
            let payload: Value =
                serde_json::to_value(&report).unwrap_or_else(|_| json!({"ok": report.ok}));
            let metric_summary = match report.objective {
                TrainObjective::Binary => format!(
                    "auc={:.4} acc={:.4} brier={:.4}",
                    report.metrics.auc.unwrap_or(0.0),
                    report.metrics.accuracy.unwrap_or(0.0),
                    report.metrics.brier.unwrap_or(0.0)
                ),
                TrainObjective::Regression => format!(
                    "rmse={:.4} mae={:.4} r2={:.4}",
                    report.metrics.rmse.unwrap_or(0.0),
                    report.metrics.mae.unwrap_or(0.0),
                    report.metrics.r2.unwrap_or(0.0)
                ),
            };
            let human = format!(
                "keel train ({}): trees={} features={} {} | out={}\n",
                report.objective.as_str(),
                report.trees_trained,
                report.num_features,
                metric_summary,
                report.output
            );
            emit_payload(&payload, format, &human, &human);
            keel_core::envelope::EXIT_OK
        }
        Err(error) => emit_error(format, error.code(), &error.to_string()),
    }
}

fn parse_train_args(args: &[OsString]) -> Result<TrainCliArgs, String> {
    let value_keys: HashSet<&str> = [
        "target",
        "objective",
        "out",
        "valid",
        "trees",
        "lr",
        "max-depth",
        "num-leaves",
        "min-child-samples",
        "l2-reg",
        "valid-split",
        "early-stopping",
        "seed",
        "receipt",
        "html",
        "dir",
    ]
    .into_iter()
    .collect();
    let flag_keys: HashSet<&str> = ["help"].into_iter().collect();

    let mut parsed = TrainCliArgs::default();
    let mut index = 0usize;
    while index < args.len() {
        let text = args[index].to_string_lossy().to_string();
        if text == "-h" {
            parsed.flags.insert("help".to_string());
            index += 1;
            continue;
        }
        if text == "-o" {
            let Some(val) = args.get(index + 1) else {
                return Err("missing value for -o".to_string());
            };
            parsed
                .values
                .insert("out".to_string(), val.to_string_lossy().to_string());
            index += 2;
            continue;
        }
        if let Some(raw) = text.strip_prefix("--") {
            let (key, inline) = raw
                .split_once('=')
                .map_or((raw, None), |(k, v)| (k, Some(v.to_string())));
            if key == "drop" || key == "id-col" {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        let Some(next) = args.get(index + 1) else {
                            return Err(format!("missing value for --{key}"));
                        };
                        index += 1;
                        next.to_string_lossy().to_string()
                    }
                };
                parsed.drop_columns.extend(
                    value
                        .split(',')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(str::to_string),
                );
            } else if value_keys.contains(key) {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        let Some(next) = args.get(index + 1) else {
                            return Err(format!("missing value for --{key}"));
                        };
                        index += 1;
                        next.to_string_lossy().to_string()
                    }
                };
                parsed.values.insert(key.to_string(), value);
            } else if flag_keys.contains(key) {
                if inline.is_some() {
                    return Err(format!("--{key} does not accept a value"));
                }
                parsed.flags.insert(key.to_string());
            } else {
                return Err(format!("unknown option --{key}"));
            }
        } else {
            parsed.positionals.push(text);
        }
        index += 1;
    }
    Ok(parsed)
}

fn print_train_help() {
    println!(
        "keel train — Train a pure-Rust LightGBM v4 GBDT model (binary or regression) scorable by `keel score`\n\n\
Usage:\n\
  keel train <DATA.csv|tsv|jsonl|parquet> --target <COL> --out <MODEL.txt> [options]\n\n\
Options:\n\
  --target <COL>            Target label column name (required)\n\
  -o, --out <PATH>          Output LightGBM v4 model path (default: model.txt)\n\
  --objective <KIND>        binary (default) or regression\n\
  --drop <COLS>             Comma-separated columns to exclude from features (e.g. id)\n\
  --id-col <COL>            Identifier column to exclude from features\n\
  --valid <PATH>            Optional explicit validation dataset\n\
  --valid-split <FLOAT>     Deterministic validation holdout fraction (default: 0.2)\n\
  --trees <N>               Number of boosting trees (default: 50)\n\
  --lr <FLOAT>              Learning rate (default: 0.1)\n\
  --max-depth <N>           Maximum tree depth (default: 4)\n\
  --num-leaves <N>          Maximum leaves per tree (default: 15)\n\
  --min-child-samples <N>   Minimum rows per leaf (default: 5)\n\
  --l2-reg <FLOAT>          L2 leaf regularization lambda (default: 1.0)\n\
  --early-stopping <N>      Stop if validation loss does not improve for N rounds\n\
  --seed <U64>              Deterministic split seed (default: 42)\n\
  --receipt, --html <PATH>  Write offline .keel.html model card receipt"
    );
}
