use std::io::IsTerminal;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum OutputFormat {
    Auto,
    Human,
    Agent,
    Json,
    Md,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedFormat {
    Human,
    Agent,
    Json,
    Md,
}

impl OutputFormat {
    pub fn resolve(self) -> ResolvedFormat {
        match self {
            Self::Auto => {
                if std::io::stdout().is_terminal() {
                    ResolvedFormat::Human
                } else {
                    ResolvedFormat::Agent
                }
            }
            Self::Human => ResolvedFormat::Human,
            Self::Agent => ResolvedFormat::Agent,
            Self::Json => ResolvedFormat::Json,
            Self::Md => ResolvedFormat::Md,
        }
    }
}

#[derive(Debug, Clone, clap::Args)]
pub struct GlobalArgs {
    #[arg(long, global = true, value_enum, default_value_t = OutputFormat::Auto)]
    pub format: OutputFormat,
    #[arg(long, global = true, value_delimiter = ',')]
    pub fields: Vec<String>,
    #[arg(long, global = true)]
    pub max_tokens: Option<usize>,
    #[arg(
        long = "db",
        alias = "dsn",
        env = "DATABASE_URL",
        global = true,
        hide_env_values = true
    )]
    pub db: Option<String>,
    #[arg(long, global = true)]
    pub no_color: bool,
}

#[cfg(test)]
mod tests {
    use super::{OutputFormat, ResolvedFormat};

    #[test]
    fn explicit_formats_resolve_exactly() {
        assert_eq!(OutputFormat::Human.resolve(), ResolvedFormat::Human);
        assert_eq!(OutputFormat::Agent.resolve(), ResolvedFormat::Agent);
        assert_eq!(OutputFormat::Json.resolve(), ResolvedFormat::Json);
        assert_eq!(OutputFormat::Md.resolve(), ResolvedFormat::Md);
    }

    #[test]
    fn auto_resolves_to_a_deterministic_terminal_mode() {
        let resolved = OutputFormat::Auto.resolve();
        assert!(matches!(
            resolved,
            ResolvedFormat::Human | ResolvedFormat::Agent
        ));
    }
}
