mod builtin;
mod describe;
mod graph_cmd;
mod registry;

use builtin::{doctor_command, extract_format, pack_command, shims_command, skill_command};
use describe::render_describe;
use graph_cmd::{graph_command, init_command};
use keel_core::cli::OutputFormat;
use registry::{core_engines, find_dispatch_engine, find_legacy};
use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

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
        "init" => return builtin_with_format(&builtin_args, init_command),
        "graph" => return builtin_with_format(&builtin_args, graph_command),
        "pack" => return builtin_with_format(&builtin_args, pack_command),
        _ => {}
    }

    let Some(engine) = find_dispatch_engine(&verb) else {
        eprintln!("unknown keel command or engine '{verb}'; run `keel --help`");
        return keel_core::envelope::EXIT_ERROR;
    };
    dispatch_engine(&engine, command_args, globals.format.as_deref())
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
        "keel {}\nUnified Keel data-stack CLI\n\nUsage:\n  keel <verb> [args...]\n  keel <hub-command> [args...]\n\nHub commands:\n  describe  Inspect the live CLI schema tree\n  skill     Print or install the compact agent router skill\n  shims     Install, inspect, or remove legacy binary symlinks\n  doctor    Report installation health\n  init      Initialize a .keel project graph\n  graph     Show, refresh, or verify the project graph\n  pack      List, inspect, or dispatch first-party packs\n\nCore engines:\n{verbs}\n\nGlobal projection:\n  --format <auto|human|agent|json|md>\n  --fields <csv>\n  --max-tokens <n>\n  --no-color\n\nLegacy engine names and multi-call argv[0] shims are also supported.",
        env!("CARGO_PKG_VERSION")
    );
}
