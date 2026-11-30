pub mod cli;
pub mod error;
pub mod manifest;
pub mod output;
pub mod runner;
pub mod skill;

use crate::cli::{Cli, Commands};
use crate::error::{EXIT_ERROR, EXIT_OK, EXIT_STEP_FAILED, Result};
use crate::manifest::PipelineManifest;
use crate::output::ResolvedFormat;
use crate::runner::ExecOptions;
use clap::Parser;
async fn run(cli: Cli, format: ResolvedFormat, use_color: bool) -> Result<i32> {
    match cli.command {
        Commands::Run {
            manifest: manifest_path,
            dry_run,
            only,
            from,
            max_parallel,
            fail_fast,
            run_dir,
            no_save,
        } => {
            let manifest = PipelineManifest::load(&manifest_path)?;
            let subset = manifest.select_subset(&only, from.as_deref())?;
            let base_dir = PipelineManifest::resolve_base_dir(&manifest_path);
            let concurrency = max_parallel
                .unwrap_or(manifest.pipeline.max_parallel)
                .max(1);

            let report = runner::execute_pipeline(
                &manifest,
                &ExecOptions {
                    base_dir,
                    subset,
                    max_parallel: concurrency,
                    fail_fast,
                    dry_run,
                    run_dir,
                    save_audit: !no_save,
                },
            )
            .await?;

            output::emit_run_report(&report, format, use_color)?;
            if report.ok {
                Ok(EXIT_OK)
            } else {
                Ok(EXIT_STEP_FAILED)
            }
        }

        Commands::Plan {
            manifest: manifest_path,
            from,
            mermaid,
        } => {
            let manifest = PipelineManifest::load(&manifest_path)?;
            let subset = manifest.select_subset(&[], from.as_deref())?;
            if mermaid {
                print!("{}", manifest.render_mermaid(&subset));
            } else {
                let plan = manifest.build_plan_report(&subset)?;
                output::emit_plan_report(&plan, format, use_color)?;
            }
            Ok(EXIT_OK)
        }

        Commands::History { run_dir, limit } => {
            let runs = runner::load_history(&run_dir, limit)?;
            output::emit_history(&run_dir, &runs, format, use_color)?;
            Ok(EXIT_OK)
        }

        Commands::Skill { install } => {
            if let Some(dir) = install {
                let installed = skill::install_skill(&dir)?;
                output::emit_skill_installed(&installed, format, use_color)?;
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

pub async fn run_from_args_async<I, T>(args: I) -> i32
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

    match run(cli, format, use_color).await {
        Ok(code) => code,
        Err(err) => {
            output::emit_error(&err, format, use_color);
            EXIT_ERROR
        }
    }
}

pub fn run_from_args<I, T>(args: I) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime.block_on(run_from_args_async(args)),
        Err(_) => keel_core::envelope::EXIT_ERROR,
    }
}
