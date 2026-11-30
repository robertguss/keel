use crate::error::QueryError;
use crate::model::QueryResult;
use serde_json::Value;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

pub fn export_result(result: &QueryResult, path: &Path) -> Result<(), QueryError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|source| QueryError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "csv" | "tsv" => write_delimited(result, path, if ext == "tsv" { b'\t' } else { b',' }),
        "jsonl" | "ndjson" => write_jsonl(result, path),
        "json" => write_json(result, path),
        _ => Err(QueryError::config(
            format!("Unsupported --out format `{}`", path.display()),
            "Use .csv, .tsv, .jsonl, or .json.",
        )),
    }
}

fn write_delimited(result: &QueryResult, path: &Path, delim: u8) -> Result<(), QueryError> {
    let mut wtr = csv::WriterBuilder::new()
        .delimiter(delim)
        .from_path(path)
        .map_err(|error| QueryError::source(error.to_string()))?;
    wtr.write_record(&result.columns)
        .map_err(|error| QueryError::source(error.to_string()))?;
    for row in &result.rows {
        let cells: Vec<String> = result
            .columns
            .iter()
            .map(|col| match row.get(col) {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
            })
            .collect();
        wtr.write_record(&cells)
            .map_err(|error| QueryError::source(error.to_string()))?;
    }
    wtr.flush().map_err(|source| QueryError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn write_jsonl(result: &QueryResult, path: &Path) -> Result<(), QueryError> {
    let file = File::create(path).map_err(|source| QueryError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut writer = BufWriter::new(file);
    for row in &result.rows {
        let line =
            serde_json::to_string(row).map_err(|error| QueryError::source(error.to_string()))?;
        writeln!(writer, "{line}").map_err(|source| QueryError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }
    writer.flush().map_err(|source| QueryError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn write_json(result: &QueryResult, path: &Path) -> Result<(), QueryError> {
    let rendered = serde_json::to_string_pretty(&result.rows)
        .map_err(|error| QueryError::source(error.to_string()))?;
    std::fs::write(path, rendered).map_err(|source| QueryError::Io {
        path: path.to_path_buf(),
        source,
    })
}
