mod audit_cmd;
mod builtin;
mod check_cmd;
mod cmdutil;
mod completions_cmd;
mod describe;
mod diff_cmd;
mod explore_cmd;
mod fuzz_cmd;
mod graph_cmd;
mod inspect_cmd;
mod pr_gate_cmd;
mod query_cmd;
mod registry;
mod report_cmd;
mod train_cmd;
mod twin_cmd;

use audit_cmd::audit_command;
use builtin::{doctor_command, extract_format, pack_command, shims_command, skill_command};
use check_cmd::check_command;
use completions_cmd::completions_command;
use describe::render_describe;
use diff_cmd::diff_command;
use explore_cmd::explore_command;
use fuzz_cmd::fuzz_command;
use graph_cmd::{graph_command, init_command};
use inspect_cmd::inspect_command;
use keel_core::cli::OutputFormat;
use pr_gate_cmd::pr_gate_command;
use query_cmd::query_command;
use registry::{core_engines, find_dispatch_engine, find_legacy};
use report_cmd::report_command;
use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use train_cmd::train_command;
use twin_cmd::twin_command;

struct LeadingGlobals {
    format: Option<String>,
    fields: Vec<String>,
    max_tokens: Option<usize>,
    rest: Vec<OsString>,
    error: Option<String>,
}

pub fn run_from_args<I, T>(args: I) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let args = args.into_iter().map(Into::into).collect::<Vec<_>>();
    let Some((argv0, tail)) = args.split_first() else {
        print_help();
        return keel_core::envelope::EXIT_OK;
    };
    if let Some(stem) = Path::new(argv0).file_stem().and_then(|stem| stem.to_str())
        && let Some(engine) = find_legacy(stem)
    {
        return (engine.run)(args);
    }

    let globals = extract_leading_globals(tail);
    if let Some(error) = globals.error {
        eprintln!("{error}");
        return keel_core::envelope::EXIT_ERROR;
    }
    let rest = globals.rest.clone();
    if rest.is_empty() {
        print_help();
        return keel_core::envelope::EXIT_OK;
    }
    let verb = rest[0].to_string_lossy().to_string();
    if matches!(verb.as_str(), "--help" | "-h") {
        print_help();
        return keel_core::envelope::EXIT_OK;
    }
    if matches!(verb.as_str(), "--version" | "-V") {
        println!("keel {}", env!("CARGO_PKG_VERSION"));
        return keel_core::envelope::EXIT_OK;
    }

    let raw_command_args = rest.iter().skip(1).cloned().collect::<Vec<_>>();
    let mut fields = globals.fields.clone();
    let mut max_tokens = globals.max_tokens;
    let command_args = match strip_projection_args(&raw_command_args, &mut fields, &mut max_tokens)
    {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}");
            return keel_core::envelope::EXIT_ERROR;
        }
    };
    if (!fields.is_empty() || max_tokens.is_some()) && std::env::var_os("KEEL_NO_REEXEC").is_none()
    {
        return dispatch_with_projection(
            &verb,
            command_args,
            globals.format.as_deref(),
            &fields,
            max_tokens,
        );
    }

    let mut builtin_args = command_args.clone();
    if let Some(format) = globals.format.as_deref() {
        builtin_args.insert(0, OsString::from(format));
        builtin_args.insert(0, OsString::from("--format"));
    }
    match verb.as_str() {
        "describe" => return describe_command(&builtin_args),
        "skill" => return skill_command(&builtin_args),
        "shims" => return builtin_with_format(&builtin_args, shims_command),
        "doctor" => return builtin_with_format(&builtin_args, doctor_command),
        "completions" => return builtin_with_format(&builtin_args, completions_command),
        "init" => return builtin_with_format(&builtin_args, init_command),
        "graph" => return builtin_with_format(&builtin_args, graph_command),
        "inspect" => return builtin_with_format(&builtin_args, inspect_command),
        "diff" => return builtin_with_format(&builtin_args, diff_command),
        "check" => return builtin_with_format(&builtin_args, check_command),
        "audit" => return builtin_with_format(&builtin_args, audit_command),
        "twin" => return builtin_with_format(&builtin_args, twin_command),
        "fuzz" => return builtin_with_format(&builtin_args, fuzz_command),
        "report" => return builtin_with_format(&builtin_args, report_command),
        "pr-gate" => return builtin_with_format(&builtin_args, pr_gate_command),
        "query" => return builtin_with_format(&builtin_args, query_command),
        "train" => return builtin_with_format(&builtin_args, train_command),
        "explore" => return builtin_with_format(&builtin_args, explore_command),
        "pack" => return builtin_with_format(&builtin_args, pack_command),
        _ => {}
    }

    let Some(engine) = find_dispatch_engine(&verb) else {
        eprintln!("unknown keel command or engine '{verb}'; run `keel --help`");
        return keel_core::envelope::EXIT_ERROR;
    };
    let command_args = hydrate_mask_config_args(&engine, command_args);
    dispatch_engine(&engine, command_args, globals.format.as_deref())
}

fn hydrate_mask_config_args(
    engine: &registry::EngineSpec,
    command_args: Vec<OsString>,
) -> Vec<OsString> {
    if engine.verb != "mask" {
        return command_args;
    }
    let mut skip_value = false;
    let has_mask_subcommand = command_args
        .iter()
        .filter_map(|arg| {
            let text = arg.to_string_lossy();
            if skip_value {
                skip_value = false;
                return None;
            }
            if matches!(text.as_ref(), "--format" | "--fields" | "--max-tokens") {
                skip_value = true;
                return None;
            }
            if text.starts_with("--format=")
                || text.starts_with("--fields=")
                || text.starts_with("--max-tokens=")
            {
                return None;
            }
            (!text.starts_with('-')).then_some(text)
        })
        .next()
        .is_some_and(|arg| arg == "mask");
    if !has_mask_subcommand {
        return command_args;
    }
    let has_config = command_args.iter().any(|arg| {
        let text = arg.to_string_lossy();
        text == "-c" || text == "--config" || text.starts_with("--config=")
    });
    if has_config {
        return command_args;
    }
    let Ok(cwd) = std::env::current_dir() else {
        return command_args;
    };
    let context = keel_graph::ProjectContext::discover(&cwd).ok().flatten();
    let Some(mask_path) = context.and_then(|context| context.mask_config_file()) else {
        return command_args;
    };
    let mut hydrated = command_args;
    hydrated.push(OsString::from("--config"));
    hydrated.push(OsString::from(mask_path.display().to_string()));
    hydrated
}

fn describe_command(args: &[OsString]) -> i32 {
    let (format, cleaned, error) = extract_format(args);
    if let Some(error) = error {
        eprintln!("{error}");
        return keel_core::envelope::EXIT_ERROR;
    }
    let path = cleaned
        .iter()
        .map(|value| value.to_string_lossy().to_string())
        .collect::<Vec<_>>();
    print!("{}", render_describe(&path, format));
    keel_core::envelope::EXIT_OK
}

fn builtin_with_format(args: &[OsString], command: fn(&[OsString], OutputFormat) -> i32) -> i32 {
    let (format, cleaned, error) = extract_format(args);
    if let Some(error) = error {
        eprintln!("{error}");
        return keel_core::envelope::EXIT_ERROR;
    }
    command(&cleaned, format)
}

fn extract_leading_globals(args: &[OsString]) -> LeadingGlobals {
    let mut format = None;
    let mut fields = Vec::new();
    let mut max_tokens = None;
    let mut error = None;
    let mut index = 0;
    while index < args.len() {
        let text = args[index].to_string_lossy();
        if text == "--format" {
            if let Some(value) = args.get(index + 1) {
                format = Some(value.to_string_lossy().to_string());
                index += 2;
                continue;
            }
            error = Some("missing value for --format".to_string());
            index += 1;
            continue;
        }
        if let Some(value) = text.strip_prefix("--format=") {
            format = Some(value.to_string());
            index += 1;
            continue;
        }
        if text == "--fields" {
            if let Some(value) = args.get(index + 1) {
                extend_fields(&mut fields, &value.to_string_lossy());
                index += 2;
                continue;
            }
            error = Some("missing value for --fields".to_string());
            index += 1;
            continue;
        }
        if let Some(value) = text.strip_prefix("--fields=") {
            extend_fields(&mut fields, value);
            index += 1;
            continue;
        }
        if text == "--max-tokens" {
            if let Some(value) = args.get(index + 1) {
                match value.to_string_lossy().parse::<usize>() {
                    Ok(parsed) => max_tokens = Some(parsed),
                    Err(_) => error = Some("invalid numeric value for --max-tokens".to_string()),
                }
                index += 2;
                continue;
            }
            error = Some("missing value for --max-tokens".to_string());
            index += 1;
            continue;
        }
        if let Some(value) = text.strip_prefix("--max-tokens=") {
            match value.parse::<usize>() {
                Ok(parsed) => max_tokens = Some(parsed),
                Err(_) => error = Some("invalid numeric value for --max-tokens".to_string()),
            }
            index += 1;
            continue;
        }
        if text == "--no-color" {
            index += 1;
            continue;
        }
        break;
    }
    LeadingGlobals {
        format,
        fields,
        max_tokens,
        rest: args.iter().skip(index).cloned().collect(),
        error,
    }
}

fn extend_fields(fields: &mut Vec<String>, value: &str) {
    fields.extend(
        value
            .split(',')
            .map(str::trim)
            .filter(|field| !field.is_empty())
            .map(str::to_string),
    );
}

fn strip_projection_args(
    args: &[OsString],
    fields: &mut Vec<String>,
    max_tokens: &mut Option<usize>,
) -> Result<Vec<OsString>, String> {
    let mut stripped = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let text = args[index].to_string_lossy();
        if text == "--fields" {
            let Some(value) = args.get(index + 1) else {
                return Err("missing value for --fields".to_string());
            };
            extend_fields(fields, &value.to_string_lossy());
            index += 2;
            continue;
        }
        if let Some(value) = text.strip_prefix("--fields=") {
            extend_fields(fields, value);
            index += 1;
            continue;
        }
        if text == "--max-tokens" {
            let Some(value) = args.get(index + 1) else {
                return Err("missing value for --max-tokens".to_string());
            };
            let Ok(parsed) = value.to_string_lossy().parse::<usize>() else {
                return Err("invalid numeric value for --max-tokens".to_string());
            };
            *max_tokens = Some(parsed);
            index += 2;
            continue;
        }
        if let Some(value) = text.strip_prefix("--max-tokens=") {
            let Ok(parsed) = value.parse::<usize>() else {
                return Err("invalid numeric value for --max-tokens".to_string());
            };
            *max_tokens = Some(parsed);
            index += 1;
            continue;
        }
        stripped.push(args[index].clone());
        index += 1;
    }
    Ok(stripped)
}

fn dispatch_engine(
    engine: &registry::EngineSpec,
    engine_args: Vec<OsString>,
    format: Option<&str>,
) -> i32 {
    let mut forwarded = Vec::with_capacity(engine_args.len() + 3);
    forwarded.push(OsString::from(engine.legacy_name));
    if let Some(format) = format {
        forwarded.push(OsString::from("--format"));
        forwarded.push(OsString::from(format));
    }
    forwarded.extend(engine_args);
    (engine.run)(forwarded)
}

fn dispatch_with_projection(
    verb: &str,
    command_args: Vec<OsString>,
    format: Option<&str>,
    fields: &[String],
    max_tokens: Option<usize>,
) -> i32 {
    let Ok(exe) = std::env::current_exe() else {
        eprintln!("failed resolving current keel executable for projection");
        return keel_core::envelope::EXIT_ERROR;
    };
    let mut reexec_args = Vec::new();
    if let Some(format) = format {
        reexec_args.push(OsString::from("--format"));
        reexec_args.push(OsString::from(format));
    }
    reexec_args.push(OsString::from(verb));
    reexec_args.extend(command_args);
    let output = std::process::Command::new(exe)
        .args(reexec_args)
        .env("KEEL_NO_REEXEC", "1")
        .stdin(std::process::Stdio::inherit())
        .output();
    let Ok(output) = output else {
        eprintln!("failed spawning keel projection subprocess");
        return keel_core::envelope::EXIT_ERROR;
    };
    let _ = std::io::stderr().write_all(&output.stderr);
    let stdout = output.stdout;
    match serde_json::from_slice::<serde_json::Value>(&stdout) {
        Ok(value) => {
            let (projected, _) = keel_core::envelope::project_json(value, fields, max_tokens);
            match serde_json::to_string(&projected) {
                Ok(rendered) => println!("{rendered}"),
                Err(_) => {
                    let _ = std::io::stdout().write_all(&stdout);
                }
            }
        }
        Err(_) => {
            let _ = std::io::stdout().write_all(&stdout);
        }
    }
    output
        .status
        .code()
        .unwrap_or(keel_core::envelope::EXIT_ERROR)
}

fn print_help() {
    let verbs = core_engines()
        .iter()
        .map(|engine| format!("  {:<8} {}", engine.verb, engine.role))
        .collect::<Vec<_>>()
        .join("\n");
    println!(
        "keel {}\nUnified Keel data-stack CLI\n\nUsage:\n  keel <verb> [args...]\n  keel <hub-command> [args...]\n\nHub commands:\n  describe  Inspect the live CLI schema tree\n  skill     Print or install the compact agent router skill\n  shims     Install, inspect, or remove legacy binary symlinks\n  doctor    Report installation health\n  completions Generate shell completion scripts (bash, zsh, fish, powershell)\n  init      Initialize a .keel project graph\n  graph     Show, refresh, or verify the project graph\n  inspect   Polymorphically inspect targets or the project graph\n  diff      Polymorphically diff queries, schemas, files, and datasets\n  check     Run the fast offline project quality gate\n  twin      Create or verify zero-PII production twins and bug-repro DBs\n  fuzz      Adversarially fuzz SQL queries in an isolated sandbox\n  report    Generate a self-contained offline .keel.html project dossier\n  pr-gate   Run the single-command CI and pull request quality gate\n  query     Run universal read-only SQL across files, sheets, and databases\n  train     Train pure-Rust LightGBM v4 GBDT models scorable by keel score\n  explore   Interactively explore datasets and databases (or emit agent snapshot)\n  pack      List, inspect, or dispatch first-party packs\n\nCore engines:\n{verbs}\n\nGlobal projection:\n  --format <auto|human|agent|json|md>\n  --fields <csv>\n  --max-tokens <n>\n  --no-color\n\nLegacy engine names and multi-call argv[0] shims are also supported.",
        env!("CARGO_PKG_VERSION")
    );
}
