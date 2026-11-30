pub mod analyzer;
pub mod cli;
pub mod error;
pub mod lineage;
pub mod output;
pub mod preprocess;
pub mod rules;
pub mod schema;
pub mod skill;

use crate::analyzer::CheckConfig;
use crate::cli::{Cli, Commands};
use crate::error::{EXIT_ERROR, EXIT_OK, EXIT_VIOLATION, Result};
use crate::output::ResolvedFormat;
use crate::rules::ALL_RULES;
use crate::schema::SchemaCatalog;
use clap::Parser;
fn run(cli: Cli, format: ResolvedFormat, use_color: bool) -> Result<i32> {
    match cli.command {
        Commands::Check {
            paths,
            schemas,
            dialect,
            select,
            ignore,
            fail_on,
            max_diagnostics,
        } => {
            let (select_set, ignore_set) = analyzer::validate_rule_filters(&select, &ignore)?;
            let catalog = if schemas.is_empty() {
                SchemaCatalog::default()
            } else {
                SchemaCatalog::load_from_paths(&schemas, dialect)?
            };

            let report = analyzer::run_check(
                &paths,
                &catalog,
                &CheckConfig {
                    dialect,
                    select: select_set,
                    ignore: ignore_set,
                    fail_on,
                    max_diagnostics,
                },
            )?;

            output::emit_check_report(&report, format, use_color)?;
            if report.passed {
                Ok(EXIT_OK)
            } else {
                Ok(EXIT_VIOLATION)
            }
        }

        Commands::Lineage {
            paths,
            schemas,
            dialect,
            target,
            column,
            mermaid,
        } => {
            let catalog = if schemas.is_empty() {
                SchemaCatalog::default()
            } else {
                SchemaCatalog::load_from_paths(&schemas, dialect)?
            };
            let report = lineage::analyze_lineage(
                &paths,
                &catalog,
                dialect,
                target.as_deref(),
                column.as_deref(),
            )?;
            if mermaid {
                print!("{}", lineage::render_mermaid(&report));
            } else {
                output::emit_lineage_report(&report, format, use_color)?;
            }
            Ok(EXIT_OK)
        }

        Commands::Rules => {
            output::emit_rules(ALL_RULES, format, use_color)?;
            Ok(EXIT_OK)
        }

        Commands::Schema { paths, dialect } => {
            let catalog = SchemaCatalog::load_from_paths(&paths, dialect)?;
            output::emit_schema(&catalog, format, use_color)?;
            Ok(EXIT_OK)
        }

        Commands::Skill { install } => {
            if let Some(dir) = install {
                let installed_path = skill::install_skill(&dir)?;
                output::emit_skill_installed(&installed_path, format, use_color)?;
            } else {
                print!("{}", skill::SKILL_MD);
            }
            Ok(EXIT_OK)
        }
    }
}

pub fn clap_command() -> clap::Command {
    <Cli as clap::CommandFactory>::command()
}

pub fn run_from_args<I, T>(args: I) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(err) => {
            let code = match err.kind() {
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion => 0,
                _ => 2,
            };
            let _print_result = err.print();
            return code;
        }
    };
    let format = output::resolve_format(cli.format);
    let use_color = output::should_use_color(cli.no_color, format);

    match run(cli, format, use_color) {
        Ok(code) => code,
        Err(err) => {
            output::emit_error(&err, format, use_color);
            EXIT_ERROR
        }
    }
}
