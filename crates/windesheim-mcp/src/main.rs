mod commands;
mod terminal;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "windesheim-mcp",
    version,
    about = "Windesheim (Ans, Brightspace, mijn.windesheim.nl) for AI agents via MCP"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
enum Command {
    /// Store your student number and password (the password goes to the OS keychain)
    Setup {
        /// Student number (s1234567) or full e-mail address
        #[arg(long)]
        account: Option<String>,
    },
    /// Log in now; shows the 2FA number to approve in Microsoft Authenticator
    Login,
    /// Show which sources have an active session
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Check keychain, session and every source (re-authenticates silently where possible)
    Doctor,
    /// Remove the stored session
    Logout {
        /// Also remove the password from the keychain
        #[arg(long)]
        forget_password: bool,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        None => {
            use clap::CommandFactory;
            Cli::command().print_help().map_err(Into::into)
        }
        Some(Command::Setup { account }) => commands::setup(account).await,
        Some(Command::Login) => commands::login().await,
        Some(Command::Status { json }) => commands::status(json).await,
        Some(Command::Doctor) => commands::doctor().await,
        Some(Command::Logout { forget_password }) => commands::logout(forget_password).await,
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_subcommands() {
        let cli = Cli::try_parse_from(["windesheim-mcp", "status", "--json"]).unwrap();
        assert_eq!(cli.command, Some(Command::Status { json: true }));
        let cli = Cli::try_parse_from(["windesheim-mcp", "logout", "--forget-password"]).unwrap();
        assert_eq!(
            cli.command,
            Some(Command::Logout {
                forget_password: true
            })
        );
        let cli =
            Cli::try_parse_from(["windesheim-mcp", "setup", "--account", "s1234567"]).unwrap();
        assert_eq!(
            cli.command,
            Some(Command::Setup {
                account: Some("s1234567".into())
            })
        );
    }

    #[test]
    fn renders_key_storage() {
        use wh_session::KeyStorage;
        assert_eq!(
            commands::key_storage_line(KeyStorage::Keychain),
            "Key store:  keychain"
        );
        assert_eq!(
            commands::key_storage_line(KeyStorage::KeyFile),
            "Key store:  key file (no keychain available)"
        );
    }

    #[test]
    fn renders_sources() {
        use wh_session::{Source, SourceState, SourceStatus};
        let out = commands::render_sources(&[
            SourceStatus {
                source: Source::Ans,
                state: SourceState::Active,
            },
            SourceStatus {
                source: Source::Brightspace,
                state: SourceState::Renewable,
            },
            SourceStatus {
                source: Source::Mijn,
                state: SourceState::Error {
                    message: "boom".into(),
                },
            },
        ]);
        assert_eq!(
            out,
            "  ans           active\n  brightspace   renews automatically\n  mijn          error: boom\n"
        );
    }
}
