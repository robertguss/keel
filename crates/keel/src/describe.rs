use crate::registry::{core_engines, find_engine};
use keel_core::cli::{OutputFormat, ResolvedFormat};
use serde_json::{Value, json};

pub fn render_describe(path: &[String], format: OutputFormat) -> String {
    let resolved = format.resolve();
    match resolved {
        ResolvedFormat::Json => {
            serde_json::to_string_pretty(&describe_json(path)).unwrap_or_else(|_| "{}".to_string())
        }
        ResolvedFormat::Agent => {
            serde_json::to_string(&describe_json(path)).unwrap_or_else(|_| "{}".to_string())
        }
        ResolvedFormat::Md => render_markdown(),
        ResolvedFormat::Human => render_human(path),
    }
}

fn render_human(path: &[String]) -> String {
    if path.is_empty() {
        let verbs = core_engines()
            .iter()
            .map(|engine| engine.verb)
            .collect::<Vec<_>>()
            .join(", ");
        return format!(
            "keel hub commands: describe, skill, shims, doctor, completions, init, graph, inspect, diff, check, twin, fuzz, report, pr-gate, query, train, explore, pack\ncore verbs: {verbs}"
        );
    }
    serde_json::to_string_pretty(&describe_json(path)).unwrap_or_else(|_| "{}".to_string())
}

fn describe_json(path: &[String]) -> Value {
    if path.is_empty() {
        return root_json();
    }
    let Some((first, rest)) = path.split_first() else {
        return root_json();
    };
    if first == "pack" {
        if let Some(pack) = rest.first()
            && pack == "canvas"
        {
            if let Some(engine) = find_engine("canvas") {
                let command = select_command((engine.clap_command)(), &rest[1..]);
                return command_json(&command);
            }
            return json!({
                "name": "canvas",
                "enabled": false,
                "error": "keel was compiled without the pack-canvas feature"
            });
        }
        return pack_json();
    }
    if let Some(engine) = find_engine(first) {
        let command = select_command((engine.clap_command)(), rest);
        return command_json(&command);
    }
    builtin_json(first)
}

fn root_json() -> Value {
    let core = core_engines()
        .iter()
        .map(|engine| {
            json!({
                "name": engine.verb,
                "legacy_name": engine.legacy_name,
                "role": engine.role,
                "subcommands": engine_subcommand_names((engine.clap_command)()),
                "schema": command_json(&(engine.clap_command)())
            })
        })
        .collect::<Vec<_>>();
    json!({
        "name": "keel",
        "version": env!("CARGO_PKG_VERSION"),
        "about": "Unified Keel data-stack CLI",
        "commands": [
            builtin_json("describe"),
            builtin_json("skill"),
            builtin_json("shims"),
            builtin_json("doctor"),
            builtin_json("completions"),
            builtin_json("init"),
            builtin_json("graph"),
            builtin_json("inspect"),
            builtin_json("diff"),
            builtin_json("check"),
            builtin_json("twin"),
            builtin_json("fuzz"),
            builtin_json("report"),
            builtin_json("pr-gate"),
            builtin_json("query"),
            builtin_json("train"),
            builtin_json("explore"),
            pack_json()
        ],
        "core_engines": core,
        "exit_codes": exit_codes()
    })
}

fn pack_json() -> Value {
    let canvas_enabled = find_engine("canvas").is_some();
    json!({
        "name": "pack",
        "about": "First-party Keel packs",
        "subcommands": [
            {"name": "list", "about": "List enabled first-party packs"},
            {"name": "info", "about": "Inspect an enabled first-party pack"},
            {"name": "canvas", "legacy_name": "dapkeel", "enabled": canvas_enabled}
        ],
        "exit_codes": exit_codes()
    })
}

fn builtin_json(name: &str) -> Value {
    match name {
        "describe" => json!({
            "name":"describe",
            "about":"Inspect the live CLI command tree",
            "args":[
                schema_arg("path", None, false, true, "PATH", (vec![], vec![], None)),
                schema_arg("format", Some("format"), false, false, "FORMAT", (vec!["auto","human","agent","json","md"], vec!["auto"], None))
            ],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        "skill" => json!({
            "name":"skill",
            "about":"Print or install the compact keel router SKILL.md",
            "args":[
                schema_arg("install", Some("install"), false, false, "DIR", (vec![], vec![], None)),
                schema_arg("format", Some("format"), false, false, "FORMAT", (vec!["auto","human","agent","json","md"], vec!["auto"], None))
            ],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        "shims" => json!({
            "name":"shims",
            "about":"Install, inspect, or remove legacy multi-call binary symlinks",
            "args":[
                schema_arg("dir", Some("dir"), false, false, "DIR", (vec![], vec![], None)),
                schema_arg("format", Some("format"), false, false, "FORMAT", (vec!["auto","human","agent","json","md"], vec!["auto"], None))
            ],
            "subcommands":[
                {"name":"install","args":[],"subcommands":[],"exit_codes":exit_codes()},
                {"name":"status","args":[],"subcommands":[],"exit_codes":exit_codes()},
                {"name":"uninstall","args":[],"subcommands":[],"exit_codes":exit_codes()}
            ],
            "exit_codes":exit_codes()
        }),
        "doctor" => json!({
            "name":"doctor",
            "about":"Report keel installation health",
            "args":[
                schema_arg("shims-dir", Some("shims-dir"), false, false, "DIR", (vec![], vec![], None)),
                schema_arg("format", Some("format"), false, false, "FORMAT", (vec!["auto","human","agent","json","md"], vec!["auto"], None))
            ],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        "completions" => json!({
            "name":"completions",
            "about":"Generate shell completion scripts for bash, zsh, fish, or powershell",
            "args":[
                schema_arg("shell", None, true, false, "SHELL", (vec!["bash","zsh","fish","powershell"], vec![], None))
            ],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        "init" => json!({
            "name":"init",
            "about":"Initialize .keel project config and build the local data graph",
            "args":[
                schema_arg("db-url", None, false, false, "DB_URL", (vec![], vec![], None)),
                schema_arg("dir", Some("dir"), false, false, "DIR", (vec![], vec![], None)),
                schema_arg("db", Some("db"), false, false, "DB_URL", (vec![], vec![], Some("DATABASE_URL"))),
                schema_arg("force", Some("force"), false, false, "BOOL", (vec![], vec![], None)),
                schema_arg("format", Some("format"), false, false, "FORMAT", (vec!["auto","human","agent","json","md"], vec!["auto"], None))
            ],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        "graph" => json!({
            "name":"graph",
            "about":"Show, refresh, or verify the initialized project data graph",
            "args":[
                schema_arg("dir", Some("dir"), false, false, "DIR", (vec![], vec![], None)),
                schema_arg("db", Some("db"), false, false, "DB_URL", (vec![], vec![], Some("DATABASE_URL"))),
                schema_arg("format", Some("format"), false, false, "FORMAT", (vec!["auto","human","agent","json","md"], vec!["auto"], None))
            ],
            "subcommands":[
                {"name":"show","args":[],"subcommands":[],"exit_codes":exit_codes()},
                {"name":"refresh","args":[],"subcommands":[],"exit_codes":exit_codes()},
                {"name":"verify","args":[],"subcommands":[],"exit_codes":exit_codes()}
            ],
            "exit_codes":exit_codes()
        }),
        "inspect" => json!({
            "name":"inspect",
            "about":"Polymorphically inspect project graphs, databases, SQL, spreadsheets, contracts, models, and datasets",
            "args":[schema_arg("target", None, false, false, "TARGET", (vec![], vec![], None))],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        "diff" => json!({
            "name":"diff",
            "about":"Polymorphically diff SQL queries, schemas, spreadsheets, contracts, drift baselines, and datasets",
            "args":[schema_arg("baseline", None, false, false, "A", (vec![], vec![], None)),schema_arg("candidate", None, false, false, "B", (vec![], vec![], None))],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        "check" => json!({
            "name":"check",
            "about":"Run the fast offline project gate across contracts, SQL, feature specs, and pipelines",
            "args":[schema_arg("path", None, false, false, "PATH", (vec![], vec![], None)),schema_arg("strict", Some("strict"), false, false, "BOOL", (vec![], vec![], None))],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        "twin" => json!({
            "name":"twin",
            "about":"Create or verify zero-PII, FK-intact production twin and --around bug-repro databases",
            "args":[
                schema_arg("source", None, false, false, "DB_URL", (vec![], vec![], None)),
                schema_arg("out", Some("out"), false, false, "PATH", (vec![], vec![], None)),
                schema_arg("db", Some("db"), false, false, "DB_URL", (vec![], vec![], Some("DATABASE_URL"))),
                schema_arg("rows", Some("rows"), false, false, "N", (vec![], vec!["500"], None)),
                schema_arg("sample", Some("sample"), false, false, "PCT", (vec![], vec![], None)),
                schema_arg("seed", Some("seed"), false, false, "U64", (vec![], vec!["42"], None)),
                schema_arg("around", Some("around"), false, true, "TABLE.COL=VAL", (vec![], vec![], None)),
                schema_arg("hops", Some("hops"), false, false, "N", (vec![], vec!["2"], None)),
                schema_arg("peers", Some("peers"), false, false, "M", (vec![], vec!["5"], None)),
                schema_arg("mask-config", Some("mask-config"), false, false, "PATH", (vec![], vec![], None)),
                schema_arg("salt", Some("salt"), false, false, "SECRET", (vec![], vec![], Some("MASKKEEL_SALT"))),
                schema_arg("receipt", Some("receipt"), false, false, "PATH", (vec![], vec![], None)),
                schema_arg("format", Some("format"), false, false, "FORMAT", (vec!["auto","human","agent","json","md"], vec!["auto"], None))
            ],
            "subcommands":[
                {"name":"create","args":[],"subcommands":[],"exit_codes":exit_codes()},
                {"name":"verify","args":[],"subcommands":[],"exit_codes":exit_codes()}
            ],
            "exit_codes":exit_codes()
        }),
        "fuzz" => json!({
            "name":"fuzz",
            "about":"Adversarially fuzz SQL queries in an isolated sandbox for NULL, fanout, zero-division, and drift bugs",
            "args":[
                schema_arg("file", None, false, false, "FILE", (vec![], vec![], None)),
                schema_arg("db", Some("db"), false, false, "DB_URL", (vec![], vec![], Some("DATABASE_URL"))),
                schema_arg("query", Some("query"), false, false, "SQL", (vec![], vec![], None)),
                schema_arg("mutations", Some("mutations"), false, false, "CSV", (vec![], vec![], None)),
                schema_arg("assert", Some("assert"), false, true, "EXPR", (vec![], vec![], None)),
                schema_arg("strict", Some("strict"), false, false, "BOOL", (vec![], vec![], None)),
                schema_arg("receipt", Some("receipt"), false, false, "PATH", (vec![], vec![], None)),
                schema_arg("format", Some("format"), false, false, "FORMAT", (vec!["auto","human","agent","json","md"], vec!["auto"], None))
            ],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        "report" => json!({
            "name":"report",
            "about":"Generate a self-contained offline .keel.html project quality & trust dossier",
            "args":[
                schema_arg("out", Some("out"), false, false, "PATH", (vec![], vec!["keel-report.keel.html"], None)),
                schema_arg("title", Some("title"), false, false, "TEXT", (vec![], vec![], None)),
                schema_arg("audit", Some("audit"), false, true, "FILE", (vec![], vec![], None)),
                schema_arg("fuzz", Some("fuzz"), false, true, "FILE", (vec![], vec![], None)),
                schema_arg("input", Some("input"), false, true, "PATH", (vec![], vec![], None)),
                schema_arg("db", Some("db"), false, false, "DB_URL", (vec![], vec![], Some("DATABASE_URL"))),
                schema_arg("format", Some("format"), false, false, "FORMAT", (vec!["auto","human","agent","json","md"], vec!["auto"], None))
            ],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        "pr-gate" => json!({
            "name":"pr-gate",
            "about":"Run the single-command CI and pull request quality gate across changed files",
            "args":[
                schema_arg("base", Some("base"), false, false, "REF", (vec![], vec![], None)),
                schema_arg("files", Some("files"), false, false, "CSV", (vec![], vec![], None)),
                schema_arg("all", Some("all"), false, false, "BOOL", (vec![], vec![], None)),
                schema_arg("strict", Some("strict"), false, false, "BOOL", (vec![], vec![], None)),
                schema_arg("verify-graph", Some("verify-graph"), false, false, "BOOL", (vec![], vec![], None)),
                schema_arg("audit-changed", Some("audit-changed"), false, false, "BOOL", (vec![], vec![], None)),
                schema_arg("fuzz-changed", Some("fuzz-changed"), false, false, "BOOL", (vec![], vec![], None)),
                schema_arg("report", Some("report"), false, false, "PATH", (vec![], vec![], None)),
                schema_arg("github-comment", Some("github-comment"), false, false, "PATH", (vec![], vec![], None)),
                schema_arg("format", Some("format"), false, false, "FORMAT", (vec!["auto","human","agent","json","md"], vec!["auto"], None))
            ],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        "query" => json!({
            "name":"query",
            "about":"Run universal read-only SQL across CSV, TSV, JSONL, Parquet, Excel/ODS, SQLite, and PostgreSQL",
            "args":[
                schema_arg("source", Some("source"), false, true, "ALIAS=PATH", (vec![], vec![], None)),
                schema_arg("file", Some("file"), false, false, "PATH", (vec![], vec![], None)),
                schema_arg("db", Some("db"), false, false, "DB_URL", (vec![], vec![], Some("DATABASE_URL"))),
                schema_arg("out", Some("out"), false, false, "PATH", (vec![], vec![], None)),
                schema_arg("limit", Some("limit"), false, false, "N", (vec![], vec![], None)),
                schema_arg("format", Some("format"), false, false, "FORMAT", (vec!["auto","human","agent","json","md"], vec!["auto"], None))
            ],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        "train" => json!({
            "name":"train",
            "about":"Train pure-Rust LightGBM v4 GBDT models (binary or regression) directly scorable by keel score",
            "args":[
                schema_arg("input", None, true, false, "DATA", (vec![], vec![], None)),
                schema_arg("target", Some("target"), true, false, "COL", (vec![], vec![], None)),
                schema_arg("out", Some("out"), false, false, "PATH", (vec![], vec!["model.txt"], None)),
                schema_arg("objective", Some("objective"), false, false, "OBJ", (vec!["binary","regression"], vec!["binary"], None)),
                schema_arg("trees", Some("trees"), false, false, "N", (vec![], vec!["50"], None)),
                schema_arg("lr", Some("lr"), false, false, "FLOAT", (vec![], vec!["0.1"], None)),
                schema_arg("max-depth", Some("max-depth"), false, false, "N", (vec![], vec!["4"], None)),
                schema_arg("valid-split", Some("valid-split"), false, false, "FLOAT", (vec![], vec!["0.2"], None)),
                schema_arg("receipt", Some("receipt"), false, false, "PATH", (vec![], vec![], None)),
                schema_arg("format", Some("format"), false, false, "FORMAT", (vec!["auto","human","agent","json","md"], vec!["auto"], None))
            ],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        "explore" => json!({
            "name":"explore",
            "about":"Interactively explore datasets and databases or emit structured agent snapshots",
            "args":[
                schema_arg("source", Some("source"), false, true, "ALIAS=PATH", (vec![], vec![], None)),
                schema_arg("db", Some("db"), false, false, "DB_URL", (vec![], vec![], Some("DATABASE_URL"))),
                schema_arg("limit", Some("limit"), false, false, "N", (vec![], vec!["10"], None)),
                schema_arg("cmd", Some("cmd"), false, false, "CMDS", (vec![], vec![], None)),
                schema_arg("format", Some("format"), false, false, "FORMAT", (vec!["auto","human","agent","json","md"], vec!["auto"], None))
            ],
            "subcommands":[],
            "exit_codes":exit_codes()
        }),
        _ => json!({"name":name,"error":"unknown command","exit_codes":exit_codes()}),
    }
}

fn schema_arg(
    name: &str,
    long: Option<&str>,
    required: bool,
    multiple: bool,
    value_name: &str,
    values: (Vec<&str>, Vec<&str>, Option<&str>),
) -> Value {
    json!({
        "name": name,
        "long": long,
        "short": null,
        "required": required,
        "global": long == Some("format"),
        "multiple": multiple,
        "value_name": [value_name],
        "possible_values": values.0,
        "default_values": values.1,
        "env": values.2
    })
}

fn select_command(mut command: clap::Command, path: &[String]) -> clap::Command {
    for segment in path {
        let Some(subcommand) = command
            .get_subcommands()
            .find(|subcommand| subcommand.get_name() == segment)
            .cloned()
        else {
            break;
        };
        command = subcommand;
    }
    command
}

fn command_json(command: &clap::Command) -> Value {
    json!({
        "name": command.get_name(),
        "about": command.get_about().map(ToString::to_string),
        "version": command.get_version(),
        "args": command.get_arguments().map(arg_json).collect::<Vec<_>>(),
        "subcommands": command.get_subcommands().map(command_json).collect::<Vec<_>>(),
        "exit_codes": exit_codes()
    })
}

fn arg_json(arg: &clap::Arg) -> Value {
    let possible_values = arg
        .get_possible_values()
        .iter()
        .map(|value| value.get_name().to_string())
        .collect::<Vec<_>>();
    let default_values = arg
        .get_default_values()
        .iter()
        .map(|value| value.to_string_lossy().to_string())
        .collect::<Vec<_>>();
    let value_names = arg
        .get_value_names()
        .map(|names| names.iter().map(ToString::to_string).collect::<Vec<_>>())
        .unwrap_or_default();
    let multiple = matches!(
        arg.get_action(),
        clap::ArgAction::Append | clap::ArgAction::Count
    ) || arg
        .get_num_args()
        .map(|range| range.max_values() != 1)
        .unwrap_or(false);
    json!({
        "name": arg.get_id().to_string(),
        "long": arg.get_long(),
        "short": arg.get_short().map(|value| value.to_string()),
        "required": arg.is_required_set(),
        "global": arg.is_global_set(),
        "multiple": multiple,
        "value_name": value_names,
        "possible_values": possible_values,
        "default_values": default_values,
        "env": arg.get_env().map(|value| value.to_string_lossy().to_string())
    })
}

fn exit_codes() -> Value {
    json!({
        "0": "success or quality checks passed",
        "1": "quality, audit, validation, or drift check failed",
        "2": "I/O, configuration, connection, parse, or usage error"
    })
}

fn engine_subcommand_names(command: clap::Command) -> Vec<String> {
    command
        .get_subcommands()
        .map(|subcommand| subcommand.get_name().to_string())
        .filter(|name| name != "help" && name != "skill")
        .collect()
}

pub fn render_markdown() -> String {
    let mut out = String::new();
    out.push_str("| verb | legacy shim | role | subcommands |\n");
    out.push_str("|---|---|---|---|\n");
    for engine in core_engines() {
        let subcommands = engine_subcommand_names((engine.clap_command)()).join(", ");
        out.push_str(&format!(
            "| `{}` | `{}` | {} | {} |\n",
            engine.verb, engine.legacy_name, engine.role, subcommands
        ));
    }
    out.push_str("\nFirst-party packs: `keel pack canvas` (legacy shim `dapkeel`).\n");
    out
}
