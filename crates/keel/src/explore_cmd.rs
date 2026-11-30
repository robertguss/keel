use crate::builtin::emit_payload;
use crate::cmdutil::{emit_error, resolve_input_path};
use crate::fuzz_cmd::resolve_db_url;
use crate::query_cmd::parse_source_binding;
use keel_core::cli::{OutputFormat, ResolvedFormat};
use keel_graph::ProjectContext;
use keel_query::{ExploreSnapshot, QuerySession, SourceBinding, export_result, render_table_human};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
struct ExploreCliArgs {
    positionals: Vec<String>,
    values: HashMap<String, String>,
    sources: Vec<String>,
    flags: HashSet<String>,
}

pub fn explore_command(args: &[OsString], format: OutputFormat) -> i32 {
    if args
        .first()
        .is_some_and(|first| matches!(first.to_string_lossy().as_ref(), "--help" | "-h"))
    {
        print_explore_help();
        return keel_core::envelope::EXIT_OK;
    }

    let parsed = match parse_explore_args(args) {
        Ok(parsed) => parsed,
        Err(error) => return emit_error(format, "E_USAGE", &error),
    };
    if parsed.flags.contains("help") {
        print_explore_help();
        return keel_core::envelope::EXIT_OK;
    }

    let base = parsed
        .values
        .get("dir")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let context = ProjectContext::discover(&base).ok().flatten();

    let mut bindings: Vec<SourceBinding> = parsed
        .sources
        .iter()
        .map(|raw| parse_source_binding(raw, &base, context.as_ref()))
        .collect();
    for pos in &parsed.positionals {
        bindings.push(parse_source_binding(pos, &base, context.as_ref()));
    }
    if bindings.is_empty() {
        let db_raw = parsed
            .values
            .get("db")
            .cloned()
            .or_else(|| parsed.values.get("dsn").cloned())
            .or_else(|| {
                std::env::var("DATABASE_URL")
                    .ok()
                    .filter(|val| !val.trim().is_empty())
            })
            .or_else(|| {
                context
                    .as_ref()
                    .and_then(|ctx| ctx.db_url().map(str::to_string))
            });
        if let Some(raw) = db_raw {
            bindings.push(SourceBinding {
                alias: None,
                spec: resolve_db_url(&raw, &base, context.as_ref()),
            });
        }
    }

    let sample_limit = match parsed.values.get("limit") {
        Some(raw) => match raw.parse::<usize>() {
            Ok(n) => n,
            Err(_) => return emit_error(format, "E_USAGE", "invalid integer for --limit"),
        },
        None => 10,
    };
    let timeout_secs = match parsed.values.get("timeout-secs") {
        Some(raw) => match raw.parse::<u64>() {
            Ok(n) => n,
            Err(_) => return emit_error(format, "E_USAGE", "invalid integer for --timeout-secs"),
        },
        None => 30,
    };

    let session = match QuerySession::open(&bindings, timeout_secs) {
        Ok(session) => session,
        Err(error) => return emit_error(format, error.code(), &error.to_string()),
    };

    if let Some(script) = parsed.values.get("cmd") {
        let mut out = String::new();
        for raw_cmd in script.split(';') {
            let cmd = raw_cmd.trim();
            if cmd.is_empty() {
                continue;
            }
            if !run_repl_command(&session, cmd, &base, sample_limit, &mut out) {
                break;
            }
        }
        print!("{out}");
        return keel_core::envelope::EXIT_OK;
    }

    let resolved = format.resolve();
    let non_interactive = parsed.flags.contains("non-interactive")
        || matches!(
            resolved,
            ResolvedFormat::Agent | ResolvedFormat::Json | ResolvedFormat::Md
        )
        || !std::io::stdin().is_terminal();

    if non_interactive {
        return emit_snapshot(&session, sample_limit, format);
    }

    run_interactive_repl(&session, &base, sample_limit);
    keel_core::envelope::EXIT_OK
}

fn emit_snapshot(session: &QuerySession, sample_limit: usize, format: OutputFormat) -> i32 {
    match session.explore_snapshot(sample_limit) {
        Ok(snapshot) => {
            let payload: Value =
                serde_json::to_value(&snapshot).unwrap_or_else(|_| json!({"ok": snapshot.ok}));
            let human = render_snapshot_text(&snapshot);
            emit_payload(&payload, format, &human, &human);
            keel_core::envelope::EXIT_OK
        }
        Err(error) => emit_error(format, error.code(), &error.to_string()),
    }
}

fn render_snapshot_text(snapshot: &ExploreSnapshot) -> String {
    let mut out = String::new();
    for table in &snapshot.tables {
        out.push_str(&format!(
            "Table `{}` ({} rows, {} cols) [{}]\n",
            table.table,
            table.row_count,
            table.columns.len(),
            table.source
        ));
        for col in &table.columns {
            let range = match (&col.min_value, &col.max_value) {
                (Some(lo), Some(hi)) => format!(" range=[{lo}..{hi}]"),
                _ => String::new(),
            };
            out.push_str(&format!(
                "  - {} ({}) nulls={} distinct={}{range}\n",
                col.name, col.data_type, col.null_count, col.distinct_count
            ));
        }
    }
    out
}

fn run_interactive_repl(session: &QuerySession, base: &Path, sample_limit: usize) {
    println!(
        "keel explore — {} table(s) loaded. Type `tables`, `schema <table>`, `head <table> [n]`, `stats <table>`, `SELECT ...`, or `quit`.",
        session.tables().len()
    );
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut line = String::new();
    loop {
        let _ = write!(stdout, "keel> ");
        let _ = stdout.flush();
        line.clear();
        match stdin.lock().read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let mut buf = String::new();
                let keep_going =
                    run_repl_command(session, line.trim(), base, sample_limit, &mut buf);
                print!("{buf}");
                if !keep_going {
                    break;
                }
            }
        }
    }
}

fn run_repl_command(
    session: &QuerySession,
    raw: &str,
    base: &Path,
    default_limit: usize,
    out: &mut String,
) -> bool {
    if raw.is_empty() {
        return true;
    }
    let lower = raw.to_ascii_lowercase();
    if matches!(lower.as_str(), "q" | "quit" | "exit" | ".quit" | ".exit") {
        return false;
    }
    if lower == "help" || lower == "?" {
        out.push_str("Commands: tables | schema [table] | head [table] [n] | stats [table] | export <table> <path.csv|jsonl> | SELECT ... | quit\n");
        return true;
    }
    if lower == "tables" || lower == ".tables" {
        for meta in session.tables() {
            out.push_str(&format!(
                "{} ({} rows, {} cols)\n",
                meta.table,
                meta.row_count,
                meta.columns.len()
            ));
        }
        return true;
    }
    if lower.starts_with("select ") || lower.starts_with("with ") || lower.starts_with("explain ") {
        match session.execute(raw, Some(100)) {
            Ok(res) => out.push_str(&render_table_human(&res)),
            Err(err) => out.push_str(&format!("error: {err}\n")),
        }
        return true;
    }

    let parts: Vec<&str> = raw.split_whitespace().collect();
    let cmd = parts.first().copied().unwrap_or("").to_ascii_lowercase();
    let default_table = session
        .tables()
        .first()
        .map(|m| m.table.as_str())
        .unwrap_or("data");

    match cmd.as_str() {
        "sql" => {
            let query = raw[3..].trim();
            match session.execute(query, Some(100)) {
                Ok(res) => out.push_str(&render_table_human(&res)),
                Err(err) => out.push_str(&format!("error: {err}\n")),
            }
        }
        "head" => {
            let table = parts.get(1).copied().unwrap_or(default_table);
            let n = parts
                .get(2)
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(default_limit);
            let sql = format!("SELECT * FROM \"{}\" LIMIT {n}", table.replace('"', "\"\""));
            match session.execute(&sql, Some(n)) {
                Ok(res) => out.push_str(&render_table_human(&res)),
                Err(err) => out.push_str(&format!("error: {err}\n")),
            }
        }
        "schema" | "stats" => {
            let filter = parts.get(1).copied();
            match session.explore_snapshot(1) {
                Ok(snap) => {
                    for table in &snap.tables {
                        if filter.is_some_and(|f| !table.table.eq_ignore_ascii_case(f)) {
                            continue;
                        }
                        out.push_str(&format!(
                            "Table `{}` ({} rows)\n",
                            table.table, table.row_count
                        ));
                        for col in &table.columns {
                            let top: Vec<String> = col
                                .top_values
                                .iter()
                                .take(3)
                                .map(|(v, c)| format!("{v}({c})"))
                                .collect();
                            out.push_str(&format!(
                                "  {} {} | nulls={} distinct={} top=[{}]\n",
                                col.name,
                                col.data_type,
                                col.null_count,
                                col.distinct_count,
                                top.join(", ")
                            ));
                        }
                    }
                }
                Err(err) => out.push_str(&format!("error: {err}\n")),
            }
        }
        "export" => {
            if parts.len() < 3 {
                out.push_str("usage: export <table> <out.csv|jsonl|json>\n");
                return true;
            }
            let table = parts[1];
            let target = resolve_input_path(parts[2], base);
            let sql = format!("SELECT * FROM \"{}\"", table.replace('"', "\"\""));
            match session.execute(&sql, None) {
                Ok(res) => match export_result(&res, &target) {
                    Ok(()) => out.push_str(&format!(
                        "exported {} rows to {}\n",
                        res.row_count,
                        target.display()
                    )),
                    Err(err) => out.push_str(&format!("error: {err}\n")),
                },
                Err(err) => out.push_str(&format!("error: {err}\n")),
            }
        }
        _ => out.push_str(&format!(
            "unknown explore command `{cmd}`; type `help` or enter a `SELECT ...` query\n"
        )),
    }
    true
}

fn parse_explore_args(args: &[OsString]) -> Result<ExploreCliArgs, String> {
    let value_keys: HashSet<&str> = ["db", "dsn", "limit", "dir", "timeout-secs", "cmd"]
        .into_iter()
        .collect();
    let flag_keys: HashSet<&str> = ["non-interactive", "help"].into_iter().collect();

    let mut parsed = ExploreCliArgs::default();
    let mut index = 0usize;
    while index < args.len() {
        let text = args[index].to_string_lossy().to_string();
        if text == "-h" {
            parsed.flags.insert("help".to_string());
            index += 1;
            continue;
        }
        if text == "-s" {
            let Some(val) = args.get(index + 1) else {
                return Err("missing value for -s".to_string());
            };
            parsed.sources.push(val.to_string_lossy().to_string());
            index += 2;
            continue;
        }
        if let Some(raw) = text.strip_prefix("--") {
            let (key, inline) = raw
                .split_once('=')
                .map_or((raw, None), |(k, v)| (k, Some(v.to_string())));
            if key == "source" {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        let Some(next) = args.get(index + 1) else {
                            return Err("missing value for --source".to_string());
                        };
                        index += 1;
                        next.to_string_lossy().to_string()
                    }
                };
                parsed.sources.push(value);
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

fn print_explore_help() {
    println!(
        "keel explore — Interactive terminal & structured agent explorer for datasets and databases\n\n\
Usage:\n\
  keel explore [SOURCE...] [options]\n\n\
Options:\n\
  -s, --source <ALIAS=PATH>   Register additional files, sheets, or DB sources (repeatable)\n\
  --db, --dsn <URL>           Database source (auto-hydrates from DATABASE_URL or .keel/keel.toml)\n\
  --limit <N>                 Sample rows per table (default: 10)\n\
  --cmd <CMDS>                Execute semicolon-separated explorer commands non-interactively\n\
  --non-interactive           Emit structured exploration snapshot instead of opening REPL\n\
  --dir <DIR>                 Project directory for .keel context discovery"
    );
}
