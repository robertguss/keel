use std::io::IsTerminal;
use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Auto,
    Human,
    Json,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedFormat {
    Human,
    Json,
    Agent,
}

impl OutputFormat {
    pub fn resolve(self) -> ResolvedFormat {
        match self {
            Self::Human => ResolvedFormat::Human,
            Self::Json => ResolvedFormat::Json,
            Self::Agent => ResolvedFormat::Agent,
            Self::Auto => {
                if std::io::stdout().is_terminal() {
                    ResolvedFormat::Human
                } else {
                    ResolvedFormat::Json
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CompileMode {
    Train,
    Live,
}

#[derive(Debug, Parser)]
#[command(
    name = "feakeel",
    version,
    about = "Leak-free point-in-time ML feature store compiler & static temporal leakage linter for PostgreSQL LATERAL queries."
)]
pub struct Cli {
    #[arg(long, global = true, value_enum, default_value_t = OutputFormat::Auto)]
    pub format: OutputFormat,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Emit a starter declarative features.toml specification
    Init {
        /// Output TOML path
        #[arg(short, long, default_value = "features.toml")]
        out: PathBuf,
    },

    /// Statically lint a features.toml spec for temporal leakage and join fan-out risks
    Validate {
        /// Declarative feature specification (.toml)
        spec: PathBuf,
    },

    /// Compile features.toml into verified zero-leakage PostgreSQL LATERAL SQL
    Compile {
        /// Declarative feature specification (.toml)
        spec: PathBuf,
        /// Compilation target: train (includes horizon-guarded label) or live (scoring only)
        #[arg(long, value_enum, default_value_t = CompileMode::Train)]
        mode: CompileMode,
        /// Write compiled SQL to file (otherwise printed in human/raw mode or JSON payload)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Also emit a matching auditkeel rules TOML file asserting grain uniqueness & zero fan-out
        #[arg(long)]
        emit_audit_rules: Option<PathBuf>,
    },

    /// Materialize features from PostgreSQL in a strictly READ ONLY transaction to CSV or JSONL
    Run {
        /// Declarative feature specification (.toml)
        spec: PathBuf,
        /// PostgreSQL connection string (or DATABASE_URL env var)
        #[arg(
            long = "db",
            alias = "dsn",
            env = "DATABASE_URL",
            hide_env_values = true
        )]
        dsn: String,
        /// Compilation target: train or live
        #[arg(long, value_enum, default_value_t = CompileMode::Train)]
        mode: CompileMode,
        /// Optional row limit for quick sampling
        #[arg(long)]
        limit: Option<usize>,
        /// Output file (.jsonl, .ndjson, .csv)
        #[arg(short, long)]
        out: PathBuf,
    },

    /// Print or install the bundled SKILL.md for AI coding agents
    Skill {
        /// Install SKILL.md into <dir>/feakeel/SKILL.md (defaults to .agents/skills)
        #[arg(long, num_args = 0..=1, default_missing_value = ".agents/skills")]
        install: Option<PathBuf>,
    },
}
