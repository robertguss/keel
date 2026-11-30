use crate::error::TrainError;
use crate::model::TrainObjective;
use indexmap::IndexSet;
use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::record::Field as ParquetField;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct FeatureSpec {
    pub name: String,
    pub is_categorical: bool,
    pub cat_levels: Vec<String>,
    pub cat_map: HashMap<String, usize>,
    pub min_val: f64,
    pub max_val: f64,
}

#[derive(Debug, Clone)]
pub struct Dataset {
    pub features: Vec<FeatureSpec>,
    pub x: Vec<Vec<f64>>,
    pub y: Vec<f64>,
}

struct RawTabular {
    headers: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
}

pub fn load_training_dataset(
    path: &Path,
    target_col: &str,
    drop_columns: &[String],
    objective: TrainObjective,
) -> Result<Dataset, TrainError> {
    let raw = read_tabular(path)?;
    build_dataset(&raw, target_col, drop_columns, objective, None)
}

pub fn load_validation_dataset(
    path: &Path,
    target_col: &str,
    objective: TrainObjective,
    train_features: &[FeatureSpec],
) -> Result<Dataset, TrainError> {
    let raw = read_tabular(path)?;
    build_dataset(&raw, target_col, &[], objective, Some(train_features))
}

fn build_dataset(
    raw: &RawTabular,
    target_col: &str,
    drop_columns: &[String],
    objective: TrainObjective,
    existing_features: Option<&[FeatureSpec]>,
) -> Result<Dataset, TrainError> {
    let Some(target_idx) = raw
        .headers
        .iter()
        .position(|header| header.eq_ignore_ascii_case(target_col))
    else {
        return Err(TrainError::config(
            format!("Target column `{target_col}` not found"),
            format!("Available columns: {}", raw.headers.join(", ")),
        ));
    };

    let drop_set: HashSet<String> = drop_columns
        .iter()
        .map(|col| col.to_ascii_lowercase())
        .collect();

    let (feature_indices, mut features): (Vec<usize>, Vec<FeatureSpec>) =
        if let Some(specs) = existing_features {
            let mut indices = Vec::with_capacity(specs.len());
            for spec in specs {
                let Some(idx) = raw
                    .headers
                    .iter()
                    .position(|h| h.eq_ignore_ascii_case(&spec.name))
                else {
                    return Err(TrainError::data(format!(
                        "Validation dataset missing feature column `{}`",
                        spec.name
                    )));
                };
                indices.push(idx);
            }
            (indices, specs.to_vec())
        } else {
            let mut indices = Vec::new();
            let mut specs = Vec::new();
            for (idx, header) in raw.headers.iter().enumerate() {
                if idx == target_idx || drop_set.contains(&header.to_ascii_lowercase()) {
                    continue;
                }
                let mut numeric_ok = true;
                let mut saw_any = false;
                let mut min_val = f64::INFINITY;
                let mut max_val = f64::NEG_INFINITY;
                let mut distinct_strs = BTreeSet::new();
                for row in &raw.rows {
                    let Some(val) = row.get(idx).and_then(|cell| cell.as_deref()) else {
                        continue;
                    };
                    let trimmed = val.trim();
                    if trimmed.is_empty()
                        || trimmed.eq_ignore_ascii_case("nan")
                        || trimmed.eq_ignore_ascii_case("null")
                    {
                        continue;
                    }
                    saw_any = true;
                    if let Ok(parsed) = trimmed.parse::<f64>()
                        && parsed.is_finite()
                    {
                        if parsed < min_val {
                            min_val = parsed;
                        }
                        if parsed > max_val {
                            max_val = parsed;
                        }
                    } else {
                        numeric_ok = false;
                        distinct_strs.insert(trimmed.to_string());
                    }
                }
                if !saw_any {
                    continue;
                }
                let (is_categorical, cat_levels, cat_map) = if numeric_ok {
                    (false, Vec::new(), HashMap::new())
                } else {
                    let levels: Vec<String> = distinct_strs.into_iter().collect();
                    let map: HashMap<String, usize> = levels
                        .iter()
                        .enumerate()
                        .map(|(i, s)| (s.clone(), i))
                        .collect();
                    (true, levels, map)
                };
                indices.push(idx);
                specs.push(FeatureSpec {
                    name: sanitize_feature_name(header),
                    is_categorical,
                    cat_levels,
                    cat_map,
                    min_val: if min_val.is_finite() { min_val } else { 0.0 },
                    max_val: if max_val.is_finite() { max_val } else { 0.0 },
                });
            }
            (indices, specs)
        };

    if features.is_empty() {
        return Err(TrainError::data(
            "No usable feature columns found after dropping target and excluded columns",
        ));
    }

    let mut x = Vec::with_capacity(raw.rows.len());
    let mut y = Vec::with_capacity(raw.rows.len());

    for row in &raw.rows {
        let Some(raw_target) = row.get(target_idx).and_then(|cell| cell.as_deref()) else {
            continue;
        };
        let Some(label) = parse_target(raw_target, objective) else {
            continue;
        };
        let mut feat_row = Vec::with_capacity(features.len());
        for (&col_idx, spec) in feature_indices.iter().zip(features.iter_mut()) {
            let cell = row
                .get(col_idx)
                .and_then(|c| c.as_deref())
                .map(str::trim)
                .filter(|s| {
                    !s.is_empty()
                        && !s.eq_ignore_ascii_case("nan")
                        && !s.eq_ignore_ascii_case("null")
                });
            let val = match cell {
                None => f64::NAN,
                Some(text) => {
                    if spec.is_categorical {
                        spec.cat_map.get(text).map_or(f64::NAN, |&code| code as f64)
                    } else {
                        text.parse::<f64>()
                            .ok()
                            .filter(|v| v.is_finite())
                            .unwrap_or(f64::NAN)
                    }
                }
            };
            feat_row.push(val);
        }
        x.push(feat_row);
        y.push(label);
    }

    if x.len() < 4 {
        return Err(TrainError::data(format!(
            "Insufficient labeled rows ({}) to train a model (need at least 4)",
            x.len()
        )));
    }

    Ok(Dataset { features, x, y })
}

pub fn split_train_valid(
    dataset: &Dataset,
    valid_split: f64,
    objective: TrainObjective,
    seed: u64,
) -> (Vec<usize>, Vec<usize>) {
    let n = dataset.y.len();
    if valid_split <= 0.0 || valid_split >= 0.9 || n < 10 {
        return ((0..n).collect(), Vec::new());
    }

    let mut train_idx = Vec::new();
    let mut valid_idx = Vec::new();

    match objective {
        TrainObjective::Binary => {
            let mut pos: Vec<(u64, usize)> = Vec::new();
            let mut neg: Vec<(u64, usize)> = Vec::new();
            for (idx, &label) in dataset.y.iter().enumerate() {
                let rank = hash_row(seed, idx);
                if label >= 0.5 {
                    pos.push((rank, idx));
                } else {
                    neg.push((rank, idx));
                }
            }
            pos.sort_by_key(|&(rank, idx)| (rank, idx));
            neg.sort_by_key(|&(rank, idx)| (rank, idx));
            for group in [pos, neg] {
                let v_cnt = ((group.len() as f64) * valid_split).round() as usize;
                let v_cnt =
                    v_cnt.clamp(usize::from(group.len() >= 2), group.len().saturating_sub(1));
                for (pos_i, (_, idx)) in group.into_iter().enumerate() {
                    if pos_i < v_cnt {
                        valid_idx.push(idx);
                    } else {
                        train_idx.push(idx);
                    }
                }
            }
        }
        TrainObjective::Regression => {
            let mut ranked: Vec<(u64, usize)> =
                (0..n).map(|idx| (hash_row(seed, idx), idx)).collect();
            ranked.sort_by_key(|&(rank, idx)| (rank, idx));
            let v_cnt = ((n as f64) * valid_split).round() as usize;
            let v_cnt = v_cnt.clamp(1, n.saturating_sub(2));
            for (pos_i, (_, idx)) in ranked.into_iter().enumerate() {
                if pos_i < v_cnt {
                    valid_idx.push(idx);
                } else {
                    train_idx.push(idx);
                }
            }
        }
    }

    train_idx.sort_unstable();
    valid_idx.sort_unstable();
    (train_idx, valid_idx)
}

fn hash_row(seed: u64, idx: usize) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(seed.to_le_bytes());
    hasher.update((idx as u64).to_le_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    u64::from_be_bytes(bytes)
}

fn sanitize_feature_name(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "feature".to_string()
    } else {
        cleaned
    }
}

fn parse_target(raw: &str, objective: TrainObjective) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    match objective {
        TrainObjective::Binary => match trimmed.to_ascii_lowercase().as_str() {
            "1" | "1.0" | "true" | "yes" | "y" => Some(1.0),
            "0" | "0.0" | "false" | "no" | "n" => Some(0.0),
            _ => trimmed
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| if v > 0.5 { 1.0 } else { 0.0 }),
        },
        TrainObjective::Regression => trimmed.parse::<f64>().ok().filter(|v| v.is_finite()),
    }
}

fn read_tabular(path: &Path) -> Result<RawTabular, TrainError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "csv" | "tsv" => read_delimited(path, if ext == "tsv" { b'\t' } else { b',' }),
        "jsonl" | "ndjson" => read_jsonl(path),
        "parquet" | "pq" => read_parquet(path),
        _ => Err(TrainError::config(
            format!("Unsupported dataset format `{}`", path.display()),
            "Use .csv, .tsv, .jsonl, or .parquet.",
        )),
    }
}

fn read_delimited(path: &Path, delim: u8) -> Result<RawTabular, TrainError> {
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delim)
        .from_path(path)
        .map_err(|error| {
            TrainError::data(format!("CSV read failed for `{}`: {error}", path.display()))
        })?;
    let headers: Vec<String> = rdr
        .headers()
        .map_err(|error| TrainError::data(error.to_string()))?
        .iter()
        .map(|h| h.trim().to_string())
        .collect();
    let mut rows = Vec::new();
    for rec in rdr.records() {
        let rec = rec.map_err(|error| TrainError::data(error.to_string()))?;
        let mut row = Vec::with_capacity(headers.len());
        for idx in 0..headers.len() {
            let cell = rec.get(idx).unwrap_or("").trim();
            row.push((!cell.is_empty()).then(|| cell.to_string()));
        }
        rows.push(row);
    }
    Ok(RawTabular { headers, rows })
}

fn read_jsonl(path: &Path) -> Result<RawTabular, TrainError> {
    let file = File::open(path).map_err(|source| TrainError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let reader = BufReader::new(file);
    let mut objects = Vec::new();
    let mut keys = IndexSet::new();
    for line in reader.lines() {
        let line = line.map_err(|source| TrainError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val: serde_json::Value = serde_json::from_str(trimmed)
            .map_err(|error| TrainError::data(format!("invalid JSONL: {error}")))?;
        if let serde_json::Value::Object(map) = val {
            for k in map.keys() {
                keys.insert(k.clone());
            }
            objects.push(map);
        }
    }
    let headers: Vec<String> = keys.into_iter().collect();
    let rows = objects
        .into_iter()
        .map(|map| {
            headers
                .iter()
                .map(|h| match map.get(h) {
                    None | Some(serde_json::Value::Null) => None,
                    Some(serde_json::Value::String(s)) => Some(s.clone()),
                    Some(other) => Some(other.to_string()),
                })
                .collect()
        })
        .collect();
    Ok(RawTabular { headers, rows })
}

fn read_parquet(path: &Path) -> Result<RawTabular, TrainError> {
    let file = File::open(path).map_err(|source| TrainError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let reader = SerializedFileReader::new(file)
        .map_err(|error| TrainError::data(format!("Parquet read failed: {error}")))?;
    let headers: Vec<String> = reader
        .metadata()
        .file_metadata()
        .schema()
        .get_fields()
        .iter()
        .map(|f| f.name().to_string())
        .collect();
    let iter = reader
        .get_row_iter(None)
        .map_err(|error| TrainError::data(error.to_string()))?;
    let mut rows = Vec::new();
    for rec in iter {
        let rec = rec.map_err(|error| TrainError::data(error.to_string()))?;
        let row: Vec<Option<String>> = rec
            .get_column_iter()
            .map(|(_, field)| match field {
                ParquetField::Null => None,
                ParquetField::Bool(b) => Some(if *b { "1" } else { "0" }.to_string()),
                ParquetField::Byte(v) => Some(v.to_string()),
                ParquetField::Short(v) => Some(v.to_string()),
                ParquetField::Int(v) => Some(v.to_string()),
                ParquetField::Long(v) => Some(v.to_string()),
                ParquetField::UByte(v) => Some(v.to_string()),
                ParquetField::UShort(v) => Some(v.to_string()),
                ParquetField::UInt(v) => Some(v.to_string()),
                ParquetField::ULong(v) => Some(v.to_string()),
                ParquetField::Float(v) => Some(v.to_string()),
                ParquetField::Double(v) => Some(v.to_string()),
                ParquetField::Str(s) => Some(s.clone()),
                other => Some(other.to_string()),
            })
            .collect();
        rows.push(row);
    }
    Ok(RawTabular { headers, rows })
}
