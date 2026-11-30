use crate::cmdutil::emit_error;
use crate::registry::core_engines;
use keel_core::cli::OutputFormat;
use std::ffi::OsString;

const HUB_COMMANDS: &[(&str, &str)] = &[
    ("describe", "Inspect the live CLI schema tree"),
    ("skill", "Print or install the compact agent router skill"),
    (
        "shims",
        "Install, inspect, or remove legacy binary symlinks",
    ),
    ("doctor", "Report installation health"),
    ("completions", "Generate shell completion scripts"),
    ("init", "Initialize a .keel project graph"),
    ("graph", "Show, refresh, or verify the project graph"),
    (
        "inspect",
        "Polymorphically inspect targets or the project graph",
    ),
    (
        "diff",
        "Polymorphically diff queries, schemas, files, and datasets",
    ),
    ("check", "Run the fast offline project quality gate"),
    (
        "twin",
        "Create or verify zero-PII production twins and bug-repro DBs",
    ),
    (
        "fuzz",
        "Adversarially fuzz SQL queries in an isolated sandbox",
    ),
    (
        "report",
        "Generate a self-contained offline .keel.html dossier",
    ),
    (
        "pr-gate",
        "Run the single-command CI and pull request quality gate",
    ),
    (
        "query",
        "Run universal read-only SQL across files, sheets, and DBs",
    ),
    ("train", "Train pure-Rust LightGBM v4 GBDT models"),
    ("explore", "Interactively explore datasets and databases"),
    ("pack", "List, inspect, or dispatch first-party packs"),
];

pub fn completions_command(args: &[OsString], format: OutputFormat) -> i32 {
    let Some(shell) = args
        .first()
        .map(|arg| arg.to_string_lossy().to_ascii_lowercase())
    else {
        return emit_error(
            format,
            "E_USAGE",
            "usage: keel completions <bash|zsh|fish|powershell>",
        );
    };
    if matches!(shell.as_str(), "--help" | "-h") {
        println!(
            "keel completions — Generate shell completion scripts\n\n\
Usage:\n\
  keel completions <bash|zsh|fish|powershell>"
        );
        return keel_core::envelope::EXIT_OK;
    }

    let script = match shell.as_str() {
        "bash" => render_bash(),
        "zsh" => render_zsh(),
        "fish" => render_fish(),
        "powershell" | "pwsh" => render_powershell(),
        other => {
            return emit_error(
                format,
                "E_USAGE",
                &format!("unsupported shell `{other}` (use: bash, zsh, fish, powershell)"),
            );
        }
    };
    print!("{script}");
    keel_core::envelope::EXIT_OK
}

fn engine_subcommands() -> Vec<(&'static str, &'static str, Vec<String>)> {
    core_engines()
        .iter()
        .map(|engine| {
            let subs = (engine.clap_command)()
                .get_subcommands()
                .map(|sub| sub.get_name().to_string())
                .filter(|name| name != "help")
                .collect::<Vec<_>>();
            (engine.verb, engine.role, subs)
        })
        .collect()
}

fn all_top_level_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = HUB_COMMANDS.iter().map(|(name, _)| *name).collect();
    for engine in core_engines() {
        names.push(engine.verb);
    }
    names
}

fn render_bash() -> String {
    let top = all_top_level_names().join(" ");
    let mut cases = String::new();
    cases.push_str("    shims) opts=\"install status uninstall\" ;;\n");
    cases.push_str("    graph) opts=\"show refresh verify\" ;;\n");
    cases.push_str("    twin) opts=\"create verify\" ;;\n");
    cases.push_str("    pack) opts=\"list info canvas\" ;;\n");
    cases.push_str("    completions) opts=\"bash zsh fish powershell\" ;;\n");
    for (verb, _, subs) in engine_subcommands() {
        if !subs.is_empty() {
            cases.push_str(&format!("    {verb}) opts=\"{}\" ;;\n", subs.join(" ")));
        }
    }
    format!(
        r#"_keel_completions() {{
  local cur prev cmd opts
  COMPREPLY=()
  cur="${{COMP_WORDS[COMP_CWORD]}}"
  prev="${{COMP_WORDS[COMP_CWORD-1]}}"
  if [[ "$prev" == "--format" ]]; then
    COMPREPLY=( $(compgen -W "auto human agent json md" -- "$cur") )
    return 0
  fi
  if [[ $COMP_CWORD -eq 1 ]]; then
    COMPREPLY=( $(compgen -W "{top} --format --fields --max-tokens --no-color --help --version" -- "$cur") )
    return 0
  fi
  cmd="${{COMP_WORDS[1]}}"
  opts=""
  case "$cmd" in
{cases}    *) opts="--format --fields --max-tokens --help" ;;
  esac
  if [[ "$cur" == -* ]]; then
    COMPREPLY=( $(compgen -W "--format --fields --max-tokens --no-color --help" -- "$cur") )
  else
    COMPREPLY=( $(compgen -W "$opts" -- "$cur") )
  fi
}}
complete -o default -F _keel_completions keel
"#
    )
}

fn render_zsh() -> String {
    let mut top_entries = String::new();
    for (name, desc) in HUB_COMMANDS {
        top_entries.push_str(&format!("    '{name}:{}'\n", desc.replace('\'', "")));
    }
    for (verb, role, _) in engine_subcommands() {
        top_entries.push_str(&format!("    '{verb}:{}'\n", role.replace('\'', "")));
    }
    let mut cases = String::new();
    cases.push_str("      shims) _values 'subcommand' install status uninstall ;;\n");
    cases.push_str("      graph) _values 'subcommand' show refresh verify ;;\n");
    cases.push_str("      twin) _values 'subcommand' create verify ;;\n");
    cases.push_str("      pack) _values 'subcommand' list info canvas ;;\n");
    cases.push_str("      completions) _values 'shell' bash zsh fish powershell ;;\n");
    for (verb, _, subs) in engine_subcommands() {
        if !subs.is_empty() {
            cases.push_str(&format!(
                "      {verb}) _values 'subcommand' {} ;;\n",
                subs.join(" ")
            ));
        }
    }
    format!(
        r#"#compdef keel
_keel() {{
  local -a commands
  commands=(
{top_entries}  )
  _arguments -C \
    '--format[Output format]:format:(auto human agent json md)' \
    '--fields[Project JSON fields]:fields:' \
    '--max-tokens[Bound output tokens]:tokens:' \
    '--no-color[Disable ANSI colors]' \
    '1:command:->cmd' \
    '*::arg:->args'
  case "$state" in
    cmd)
      _describe 'command' commands
      ;;
    args)
      case "$words[1]" in
{cases}      esac
      ;;
  esac
}}
compdef _keel keel
"#
    )
}

fn render_fish() -> String {
    let mut out = String::new();
    out.push_str("complete -c keel -l format -xa 'auto human agent json md' -d 'Output format'\n");
    out.push_str("complete -c keel -l fields -r -d 'Comma-separated JSON projection fields'\n");
    out.push_str("complete -c keel -l max-tokens -r -d 'Maximum output tokens'\n");
    out.push_str("complete -c keel -l no-color -d 'Disable ANSI colors'\n");
    for (name, desc) in HUB_COMMANDS {
        out.push_str(&format!(
            "complete -c keel -n '__fish_use_subcommand' -a '{name}' -d '{}'\n",
            desc.replace('\'', "")
        ));
    }
    for (verb, role, subs) in engine_subcommands() {
        out.push_str(&format!(
            "complete -c keel -n '__fish_use_subcommand' -a '{verb}' -d '{}'\n",
            role.replace('\'', "")
        ));
        for sub in subs {
            out.push_str(&format!(
                "complete -c keel -n '__fish_seen_subcommand_from {verb}' -a '{sub}'\n"
            ));
        }
    }
    for sub in ["bash", "zsh", "fish", "powershell"] {
        out.push_str(&format!(
            "complete -c keel -n '__fish_seen_subcommand_from completions' -a '{sub}'\n"
        ));
    }
    for sub in ["show", "refresh", "verify"] {
        out.push_str(&format!(
            "complete -c keel -n '__fish_seen_subcommand_from graph' -a '{sub}'\n"
        ));
    }
    for sub in ["create", "verify"] {
        out.push_str(&format!(
            "complete -c keel -n '__fish_seen_subcommand_from twin' -a '{sub}'\n"
        ));
    }
    for sub in ["list", "info", "canvas"] {
        out.push_str(&format!(
            "complete -c keel -n '__fish_seen_subcommand_from pack' -a '{sub}'\n"
        ));
    }
    out
}

fn render_powershell() -> String {
    let top_quoted = all_top_level_names()
        .into_iter()
        .map(|name| format!("'{name}'"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        r#"Register-ArgumentCompleter -Native -CommandName 'keel' -ScriptBlock {{
  param($wordToComplete, $commandAst, $cursorPosition)
  $commands = @({top_quoted})
  $commands | Where-Object {{ $_ -like "$wordToComplete*" }} | ForEach-Object {{
    [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)
  }}
}}
"#
    )
}
