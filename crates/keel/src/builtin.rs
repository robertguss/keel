use crate::registry::{core_engines, engines};
use keel_core::cli::{OutputFormat, ResolvedFormat};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const KEEL_SKILL_MD: &str = include_str!("../SKILL.md");

pub fn extract_format(args: &[OsString]) -> (OutputFormat, Vec<OsString>, Option<String>) {
    let mut format = OutputFormat::Auto;
    let mut cleaned = Vec::new();
    let mut index = 0;
    let mut error = None;
    while index < args.len() {
        let text = args[index].to_string_lossy();
        let value = if text == "--format" {
            let Some(value) = args.get(index + 1) else {
                error = Some("missing value for --format".to_string());
                index += 1;
                continue;
            };
            index += 2;
            Some(value.to_string_lossy().to_string())
        } else if let Some(value) = text.strip_prefix("--format=") {
            index += 1;
            Some(value.to_string())
        } else {
            cleaned.push(args[index].clone());
            index += 1;
            None
        };
        if let Some(value) = value {
            match value.as_str() {
                "auto" => format = OutputFormat::Auto,
                "human" => format = OutputFormat::Human,
                "agent" => format = OutputFormat::Agent,
                "json" => format = OutputFormat::Json,
                "md" => format = OutputFormat::Md,
                other => error = Some(format!("invalid --format value '{other}'")),
            }
        }
    }
    (format, cleaned, error)
}

pub fn emit_payload(payload: &Value, format: OutputFormat, human: &str, md: &str) {
    match format.resolve() {
        ResolvedFormat::Json => println!(
            "{}",
            serde_json::to_string_pretty(payload).unwrap_or_else(|_| "{}".to_string())
        ),
        ResolvedFormat::Agent => println!(
            "{}",
            serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string())
        ),
        ResolvedFormat::Md => print!("{md}"),
        ResolvedFormat::Human => print!("{human}"),
    }
}

pub fn skill_command(args: &[OsString]) -> i32 {
    let mut install = None;
    let mut index = 0;
    while index < args.len() {
        let text = args[index].to_string_lossy();
        if text == "--install" {
            if let Some(value) = args.get(index + 1) {
                if !value.to_string_lossy().starts_with("--") {
                    install = Some(PathBuf::from(value));
                    index += 1;
                } else {
                    install = Some(PathBuf::from(".agents/skills"));
                }
            } else {
                install = Some(PathBuf::from(".agents/skills"));
            }
        } else if let Some(value) = text.strip_prefix("--install=") {
            install = Some(PathBuf::from(value));
        }
        index += 1;
    }
    if let Some(dir) = install {
        return match keel_core::skill::install_skill_file(&dir, "keel", KEEL_SKILL_MD) {
            Ok(path) => {
                eprintln!("installed keel skill to {}", path.display());
                keel_core::envelope::EXIT_OK
            }
            Err(error) => {
                eprintln!("{error}");
                keel_core::envelope::EXIT_ERROR
            }
        };
    }
    print!("{KEEL_SKILL_MD}");
    keel_core::envelope::EXIT_OK
}

pub fn pack_command(args: &[OsString], format: OutputFormat) -> i32 {
    let Some(action) = args
        .first()
        .map(|value| value.to_string_lossy().to_string())
    else {
        eprintln!("usage: keel pack <list|info|canvas> [args...]");
        return keel_core::envelope::EXIT_ERROR;
    };
    if action == "list" {
        let packs = engines()
            .iter()
            .filter(|engine| engine.is_pack)
            .map(|engine| {
                json!({"name":engine.verb,"legacy_name":engine.legacy_name,"enabled":true,"role":engine.role})
            })
            .collect::<Vec<_>>();
        let payload = json!({"ok":true,"packs":packs});
        let human = if payload["packs"].as_array().map_or(0, Vec::len) == 0 {
            "no first-party packs enabled\n".to_string()
        } else {
            "enabled packs: canvas (legacy shim dapkeel)\n".to_string()
        };
        emit_payload(&payload, format, &human, &human);
        return keel_core::envelope::EXIT_OK;
    }
    if action == "info" {
        let Some(name) = args.get(1).map(|value| value.to_string_lossy().to_string()) else {
            eprintln!("usage: keel pack info <name>");
            return keel_core::envelope::EXIT_ERROR;
        };
        let canvas_role = "Canvas Data 2 synchronization and schema export pack";
        let Some((enabled, role, subcommands)) = engines()
            .into_iter()
            .find(|engine| engine.is_pack && (engine.verb == name || engine.legacy_name == name))
            .map(|pack| {
                let subcommands = (pack.clap_command)()
                    .get_subcommands()
                    .map(|command| command.get_name().to_string())
                    .filter(|name| name != "help")
                    .collect::<Vec<_>>();
                (true, pack.role.to_string(), subcommands)
            })
            .or_else(|| {
                (name == "canvas" || name == "dapkeel")
                    .then(|| (false, canvas_role.to_string(), Vec::<String>::new()))
            })
        else {
            eprintln!("unknown pack '{name}'; run `keel pack list` to inspect enabled packs");
            return keel_core::envelope::EXIT_ERROR;
        };
        let payload = json!({
            "ok": true,
            "name": "canvas",
            "legacy_name": "dapkeel",
            "enabled": enabled,
            "feature": "pack-canvas",
            "role": role,
            "subcommands": subcommands,
            "convention": "keel pack canvas <subcommand> [args...]"
        });
        let human = format!(
            "pack canvas (dapkeel) | enabled={} | subcommands: {}\n",
            enabled,
            payload["subcommands"]
                .as_array()
                .map(|items| items
                    .iter()
                    .filter_map(|item| item.as_str())
                    .collect::<Vec<_>>()
                    .join(", "))
                .unwrap_or_default()
        );
        emit_payload(&payload, format, &human, &human);
        return keel_core::envelope::EXIT_OK;
    }
    if action != "canvas" {
        eprintln!("unknown pack '{action}'; use `keel pack list` or `keel pack info <name>`");
        return keel_core::envelope::EXIT_ERROR;
    }
    let mut forwarded = Vec::new();
    if format != OutputFormat::Auto {
        forwarded.push(OsString::from("--format"));
        forwarded.push(OsString::from(match format {
            OutputFormat::Human => "human",
            OutputFormat::Agent => "agent",
            OutputFormat::Json => "json",
            OutputFormat::Md => "md",
            OutputFormat::Auto => "auto",
        }));
    }
    forwarded.extend(args.iter().skip(1).cloned());
    dispatch_pack_canvas(forwarded)
}

#[cfg(feature = "pack-canvas")]
fn dispatch_pack_canvas(args: Vec<OsString>) -> i32 {
    let mut forwarded = Vec::with_capacity(args.len() + 1);
    forwarded.push(OsString::from("dapkeel"));
    forwarded.extend(args);
    dapkeel::run_from_args(forwarded)
}

#[cfg(not(feature = "pack-canvas"))]
fn dispatch_pack_canvas(_args: Vec<OsString>) -> i32 {
    eprintln!(
        "keel was compiled without the pack-canvas feature; rebuild with `--features pack-canvas`"
    );
    keel_core::envelope::EXIT_ERROR
}

pub fn doctor_command(args: &[OsString], format: OutputFormat) -> i32 {
    let shims_dir = option_value(args, "--shims-dir").map(PathBuf::from);
    let exe = std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "unknown".to_string());
    let packs = engines()
        .iter()
        .filter(|engine| engine.is_pack)
        .map(|engine| engine.verb)
        .collect::<Vec<_>>();
    let shim_report = shims_dir.as_deref().map(inspect_shims);
    let shim_ok = shim_report
        .as_ref()
        .map(|report| report.iter().all(|entry| entry.ok))
        .unwrap_or(true);
    let payload = json!({
        "ok": shim_ok,
        "version": env!("CARGO_PKG_VERSION"),
        "binary": exe,
        "packs": packs,
        "core_engines": core_engines().len(),
        "shims": shim_report.map(|entries| entries.iter().map(|entry| json!({
            "name": entry.name,
            "path": entry.path,
            "installed": entry.installed,
            "ok": entry.ok
        })).collect::<Vec<_>>())
    });
    let human = format!(
        "keel {} | binary: {} | core engines: {} | packs: {}\n",
        env!("CARGO_PKG_VERSION"),
        payload["binary"].as_str().unwrap_or("unknown"),
        core_engines().len(),
        if packs.is_empty() {
            "none".to_string()
        } else {
            packs.join(", ")
        }
    );
    emit_payload(&payload, format, &human, &human);
    keel_core::envelope::EXIT_OK
}

struct ShimEntry {
    name: String,
    path: String,
    installed: bool,
    ok: bool,
}

pub fn shims_command(args: &[OsString], format: OutputFormat) -> i32 {
    let Some(action) = args
        .first()
        .map(|value| value.to_string_lossy().to_string())
    else {
        eprintln!("usage: keel shims <install|status|uninstall> [--dir <DIR>]");
        return keel_core::envelope::EXIT_ERROR;
    };
    let dir = option_value(args, "--dir")
        .map(PathBuf::from)
        .unwrap_or_else(default_shim_dir);
    match action.as_str() {
        "install" => install_shims(&dir, format),
        "status" => status_shims(&dir, format),
        "uninstall" => uninstall_shims(&dir, format),
        _ => {
            eprintln!("unknown shims action '{action}'");
            keel_core::envelope::EXIT_ERROR
        }
    }
}

fn default_shim_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local")
        .join("bin")
}

fn option_value(args: &[OsString], name: &str) -> Option<String> {
    let mut index = 0;
    while index < args.len() {
        let text = args[index].to_string_lossy();
        if text == name {
            return args
                .get(index + 1)
                .map(|value| value.to_string_lossy().to_string());
        }
        if let Some(value) = text.strip_prefix(&format!("{name}=")) {
            return Some(value.to_string());
        }
        index += 1;
    }
    None
}

fn shim_names() -> Vec<&'static str> {
    engines()
        .iter()
        .map(|engine| engine.legacy_name)
        .collect::<Vec<_>>()
}

fn inspect_shims(dir: &Path) -> Vec<ShimEntry> {
    let exe = std::env::current_exe().ok();
    shim_names()
        .iter()
        .map(|name| {
            let path = dir.join(name);
            let installed = path.is_symlink();
            let ok = installed
                && exe.as_ref().is_some_and(|exe| {
                    std::fs::read_link(&path)
                        .map(|target| target == *exe)
                        .unwrap_or(false)
                });
            ShimEntry {
                name: (*name).to_string(),
                path: path.display().to_string(),
                installed,
                ok,
            }
        })
        .collect()
}

#[cfg(unix)]
fn create_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn create_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

fn install_shims(dir: &Path, format: OutputFormat) -> i32 {
    if let Err(error) = std::fs::create_dir_all(dir) {
        eprintln!("failed creating {}: {error}", dir.display());
        return keel_core::envelope::EXIT_ERROR;
    }
    let Ok(exe) = std::env::current_exe() else {
        eprintln!("failed resolving current keel executable");
        return keel_core::envelope::EXIT_ERROR;
    };
    let mut failures = Vec::new();
    for name in shim_names() {
        let path = dir.join(name);
        if path.is_symlink()
            && let Err(error) = std::fs::remove_file(&path)
        {
            failures.push(format!("{}: {error}", path.display()));
            continue;
        }
        if path.exists() {
            failures.push(format!("{} exists and is not a symlink", path.display()));
            continue;
        }
        if let Err(error) = create_symlink(&exe, &path) {
            failures.push(format!("{}: {error}", path.display()));
        }
    }
    let entries = inspect_shims(dir);
    emit_shim_report("install", entries, &failures, format)
}

fn status_shims(dir: &Path, format: OutputFormat) -> i32 {
    emit_shim_report("status", inspect_shims(dir), &[], format)
}

fn uninstall_shims(dir: &Path, format: OutputFormat) -> i32 {
    let mut failures = Vec::new();
    for name in shim_names() {
        let path = dir.join(name);
        if path.is_symlink()
            && let Err(error) = std::fs::remove_file(&path)
        {
            failures.push(format!("{}: {error}", path.display()));
        }
    }
    let entries = inspect_shims(dir);
    emit_shim_report("uninstall", entries, &failures, format)
}

fn emit_shim_report(
    action: &str,
    entries: Vec<ShimEntry>,
    failures: &[String],
    format: OutputFormat,
) -> i32 {
    let ok = failures.is_empty()
        && match action {
            "install" => entries.iter().all(|entry| entry.ok),
            "uninstall" => entries.iter().all(|entry| !entry.installed),
            _ => true,
        };
    let payload = json!({
        "ok": ok,
        "action": action,
        "failures": failures,
        "shims": entries.iter().map(|entry| json!({
            "name": entry.name,
            "path": entry.path,
            "installed": entry.installed,
            "ok": entry.ok
        })).collect::<Vec<_>>()
    });
    let installed = entries.iter().filter(|entry| entry.installed).count();
    let human = format!(
        "shims {action}: ok={ok} installed={installed}/{}\n",
        entries.len()
    );
    emit_payload(&payload, format, &human, &human);
    if ok {
        keel_core::envelope::EXIT_OK
    } else {
        keel_core::envelope::EXIT_ERROR
    }
}
