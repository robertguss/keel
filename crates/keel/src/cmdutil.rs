use keel_core::cli::{OutputFormat, ResolvedFormat};
use serde_json::json;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct OptionOccurrence {
    pub key: String,
    pub value: Option<String>,
    pub index: usize,
    pub value_index: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct ScannedArgs {
    pub args: Vec<OsString>,
    pub positionals: Vec<(usize, String)>,
    pub options: Vec<OptionOccurrence>,
    pub flags: Vec<(usize, String)>,
}

pub fn scan_args(args: &[OsString]) -> ScannedArgs {
    let mut positionals = Vec::new();
    let mut options = Vec::new();
    let mut flags = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let text = args[index].to_string_lossy().to_string();
        if let Some(raw) = text.strip_prefix("--") {
            let (key, inline) = raw
                .split_once('=')
                .map_or((raw, None), |(key, value)| (key, Some(value.to_string())));
            if inline.is_some() || option_takes_value(key) {
                let (value, value_index) = if let Some(value) = inline {
                    (Some(value), None)
                } else {
                    args.get(index + 1).map_or((None, None), |value| {
                        (Some(value.to_string_lossy().to_string()), Some(index + 1))
                    })
                };
                options.push(OptionOccurrence {
                    key: key.to_string(),
                    value,
                    index,
                    value_index,
                });
                if value_index.is_some() {
                    index += 1;
                }
            } else {
                flags.push((index, key.to_string()));
            }
        } else {
            positionals.push((index, text));
        }
        index += 1;
    }
    ScannedArgs {
        args: args.to_vec(),
        positionals,
        options,
        flags,
    }
}

fn option_takes_value(key: &str) -> bool {
    matches!(
        key,
        "format"
            | "fields"
            | "max-tokens"
            | "dir"
            | "db"
            | "dsn"
            | "table"
            | "query"
            | "sql"
            | "rules"
            | "assert"
            | "trace-key"
            | "key"
            | "max-fanout"
            | "max-drop-pct"
            | "samples"
            | "spot-checks"
            | "timeout-secs"
            | "html"
            | "fail-on"
            | "dialect"
            | "baseline-query"
            | "candidate-query"
            | "baseline-table"
            | "candidate-table"
            | "limit"
            | "max-row-delta-pct"
            | "max-ks"
            | "max-tvd"
            | "schema"
            | "exclude-schema"
            | "header-row"
            | "max-samples"
            | "input-format"
            | "baseline-format"
            | "current-format"
            | "json-path"
            | "where"
            | "out"
            | "sheet"
            | "to"
            | "config"
            | "salt"
            | "email-domain"
            | "date-shift-days"
            | "sample"
            | "bins"
            | "score-col"
            | "label-col"
            | "ignore"
            | "categorical"
            | "psi-warn"
            | "psi-fail"
            | "ks-warn"
            | "ks-fail"
            | "js-warn"
            | "js-fail"
            | "missing-warn"
            | "missing-fail"
            | "ece-fail"
            | "rows"
            | "seed"
            | "around"
            | "hops"
            | "peers"
            | "lookup-threshold"
            | "mask-config"
            | "receipt"
            | "mutations"
            | "title"
            | "audit"
            | "fuzz"
            | "input"
            | "base"
            | "files"
            | "report"
            | "github-comment"
            | "source"
            | "file"
            | "target"
            | "objective"
            | "drop"
            | "id-col"
            | "valid"
            | "trees"
            | "lr"
            | "max-depth"
            | "num-leaves"
            | "min-child-samples"
            | "l2-reg"
            | "valid-split"
            | "early-stopping"
            | "cmd"
    )
}

pub fn option_value<'a>(scan: &'a ScannedArgs, keys: &[&str]) -> Option<&'a str> {
    scan.options
        .iter()
        .rev()
        .find(|option| keys.contains(&option.key.as_str()))
        .and_then(|option| option.value.as_deref())
}

pub fn has_option(scan: &ScannedArgs, keys: &[&str]) -> bool {
    scan.options
        .iter()
        .any(|option| keys.contains(&option.key.as_str()))
}

pub fn consume_option(scan: &ScannedArgs, consumed: &mut BTreeSet<usize>, keys: &[&str]) {
    for option in &scan.options {
        if keys.contains(&option.key.as_str()) {
            consumed.insert(option.index);
            if let Some(value_index) = option.value_index {
                consumed.insert(value_index);
            }
        }
    }
}

pub fn consume_positional(scan: &ScannedArgs, consumed: &mut BTreeSet<usize>, ordinal: usize) {
    if let Some((index, _)) = scan.positionals.get(ordinal) {
        consumed.insert(*index);
    }
}

pub fn consume_flag(scan: &ScannedArgs, consumed: &mut BTreeSet<usize>, keys: &[&str]) {
    for (index, key) in &scan.flags {
        if keys.contains(&key.as_str()) {
            consumed.insert(*index);
        }
    }
}

pub fn has_flag(scan: &ScannedArgs, keys: &[&str]) -> bool {
    scan.flags
        .iter()
        .any(|(_, key)| keys.contains(&key.as_str()))
}

pub fn remaining_args(scan: &ScannedArgs, consumed: &BTreeSet<usize>) -> Vec<OsString> {
    scan.args
        .iter()
        .enumerate()
        .filter(|(index, _)| !consumed.contains(index))
        .map(|(_, arg)| arg.clone())
        .collect()
}

pub fn format_name(format: OutputFormat) -> &'static str {
    match format {
        OutputFormat::Auto => "auto",
        OutputFormat::Human => "human",
        OutputFormat::Agent => "agent",
        OutputFormat::Json => "json",
        OutputFormat::Md => "md",
    }
}

pub fn engine_args(
    binary: &str,
    format: OutputFormat,
    subcommand: &str,
    positional: &[String],
    remaining: &[OsString],
) -> Vec<OsString> {
    let mut forwarded = Vec::with_capacity(positional.len() + remaining.len() + 5);
    forwarded.push(OsString::from(binary));
    forwarded.push(OsString::from("--format"));
    forwarded.push(OsString::from(format_name(format)));
    forwarded.push(OsString::from(subcommand));
    forwarded.extend(positional.iter().map(OsString::from));
    forwarded.extend(remaining.iter().cloned());
    forwarded
}

pub fn emit_error(format: OutputFormat, code: &str, message: &str) -> i32 {
    match format.resolve() {
        ResolvedFormat::Agent | ResolvedFormat::Json => {
            eprintln!(
                "{}",
                serde_json::to_string(&json!({"ok":false,"code":code,"message":message}))
                    .unwrap_or_else(|_| "{\"ok\":false}".to_string())
            );
        }
        _ => eprintln!("{message}"),
    }
    keel_core::envelope::EXIT_ERROR
}

pub fn working_dir(scan: &ScannedArgs) -> PathBuf {
    option_value(scan, &["dir"])
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn resolve_input_path(raw: &str, base: &Path) -> PathBuf {
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

pub fn first_positional(scan: &ScannedArgs) -> Option<&str> {
    scan.positionals.first().map(|(_, value)| value.as_str())
}
