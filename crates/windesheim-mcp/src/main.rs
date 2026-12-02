mod ans;
mod commands;
mod terminal;

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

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
    /// Run the MCP server on stdin/stdout (this is what AI clients start)
    Serve,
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
    /// Ans: courses, assignments, results and files (read only)
    Ans {
        #[command(subcommand)]
        command: AnsCommand,
    },
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
enum AnsCommand {
    /// Your courses of a school year
    Courses {
        /// The school year by its first calendar year (2026 for 2026/27)
        #[arg(long)]
        year: Option<i32>,
        #[arg(long)]
        json: bool,
    },
    /// Assignments with their deadline and phase
    Assignments {
        /// A course id or part of its name (default: every course)
        #[arg(long)]
        course: Option<String>,
        /// upcoming, open, closed or unknown
        #[arg(long, value_parser = ans::parse_phase)]
        status: Option<wh_ans::Phase>,
        #[arg(long)]
        json: bool,
    },
    /// One assignment: state, files, points per question, rubric and comments
    Result {
        /// The assignment id (from `ans assignments`)
        assignment: u64,
        #[arg(long)]
        json: bool,
    },
    /// Download a file by its upload id (from `ans result`)
    Download {
        file: String,
        /// Directory to save into (default: the downloads dir in the state dir)
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
}

/// Run the command on a Tokio runtime and turn its result into the exit code. The runtime is
/// shut down without waiting for blocking tasks: a 2FA code prompt that timed out still sits in a
/// blocking stdin read, and `#[tokio::main]` would wait for it (the process would hang).
fn run(fut: impl Future<Output = commands::CliResult>) -> ExitCode {
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("error: cannot start the async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = rt.block_on(fut);
    rt.shutdown_timeout(Duration::from_millis(100));
    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    };
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    code
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    run(async move {
        match cli.command {
            None => {
                use clap::CommandFactory;
                Cli::command().print_help().map_err(Into::into)
            }
            Some(Command::Serve) => commands::serve().await,
            Some(Command::Setup { account }) => commands::setup(account).await,
            Some(Command::Login) => commands::login().await,
            Some(Command::Status { json }) => commands::status(json).await,
            Some(Command::Doctor) => commands::doctor().await,
            Some(Command::Logout { forget_password }) => commands::logout(forget_password).await,
            Some(Command::Ans { command }) => match command {
                AnsCommand::Courses { year, json } => ans::courses(year, json).await,
                AnsCommand::Assignments {
                    course,
                    status,
                    json,
                } => ans::assignments(course, status, json).await,
                AnsCommand::Result { assignment, json } => ans::result(assignment, json).await,
                AnsCommand::Download { file, dir, json } => ans::download(file, dir, json).await,
            },
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn exit_does_not_wait_for_a_pending_blocking_read() {
        // stands in for TerminalMfa::ask_code's stdin read after the 2FA timeout
        let started = std::time::Instant::now();
        let code = run(async {
            tokio::task::spawn_blocking(|| std::thread::sleep(std::time::Duration::from_secs(5)));
            Err("2FA was not completed".into())
        });
        assert_eq!(code, ExitCode::FAILURE);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "exit waited {:?} for the blocking task",
            started.elapsed()
        );
    }

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_subcommands() {
        let cli = Cli::try_parse_from(["windesheim-mcp", "serve"]).unwrap();
        assert_eq!(cli.command, Some(Command::Serve));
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
    fn parses_the_ans_subcommands() {
        let cli = Cli::try_parse_from(["windesheim-mcp", "ans", "courses", "--json"]).unwrap();
        assert_eq!(
            cli.command,
            Some(Command::Ans {
                command: AnsCommand::Courses {
                    year: None,
                    json: true
                }
            })
        );
        let cli = Cli::try_parse_from([
            "windesheim-mcp",
            "ans",
            "assignments",
            "--course",
            "BC1",
            "--status",
            "Open",
        ])
        .unwrap();
        assert_eq!(
            cli.command,
            Some(Command::Ans {
                command: AnsCommand::Assignments {
                    course: Some("BC1".into()),
                    status: Some(wh_ans::Phase::Open),
                    json: false
                }
            })
        );
        assert!(
            Cli::try_parse_from(["windesheim-mcp", "ans", "assignments", "--status", "soon"])
                .is_err()
        );
        let cli = Cli::try_parse_from(["windesheim-mcp", "ans", "result", "1947974"]).unwrap();
        assert_eq!(
            cli.command,
            Some(Command::Ans {
                command: AnsCommand::Result {
                    assignment: 1947974,
                    json: false
                }
            })
        );
        let cli = Cli::try_parse_from([
            "windesheim-mcp",
            "ans",
            "download",
            "30000001",
            "--dir",
            "/tmp/x",
        ])
        .unwrap();
        assert_eq!(
            cli.command,
            Some(Command::Ans {
                command: AnsCommand::Download {
                    file: "30000001".into(),
                    dir: Some(PathBuf::from("/tmp/x")),
                    json: false
                }
            })
        );
        // no write commands: upload and submit need the MCP confirmation
        assert!(Cli::try_parse_from(["windesheim-mcp", "ans", "submit", "1"]).is_err());
    }

    #[test]
    fn ans_text_cannot_steer_the_terminal() {
        use wh_ans::{AssignmentResult, Course, ResultState, Upload};
        let out = ans::render_courses(&[Course {
            id: 1,
            name: "Evil\u{1b}[2J\nCourse\u{202e}".into(),
        }]);
        assert_eq!(out, "         1  Evil [2J Course \n");
        let r = AssignmentResult {
            assignment_id: 1,
            title: "T".into(),
            state: ResultState::Open,
            uploads: vec![Upload {
                upload_id: 2,
                name: "a\rb.pdf".into(),
                uploaded_at: None,
            }],
            result: None,
            landing: None,
        };
        let out = ans::render_result(&r, "\"T\u{7}\" is open.");
        assert_eq!(out, "\"T \" is open.\n  uploaded         2  a b.pdf\n");
    }

    #[test]
    fn renders_ans_courses_and_assignments() {
        use wh_ans::{Assignment, Course, Phase};
        assert_eq!(
            ans::render_courses(&[Course {
                id: 716245,
                name: "TN ICT Propedeuse BC1".into()
            }]),
            "    716245  TN ICT Propedeuse BC1\n"
        );
        let a = Assignment {
            id: 1947974,
            course_id: 716245,
            course: "BC1".into(),
            title: "DP18 - IP Plan".into(),
            kind: None,
            ans_status: None,
            dates: None,
            starts_at: None,
            ends_at: Some("2026-12-15T17:00".into()),
            location: None,
        };
        let out = ans::render_assignments(&[wh_mcp::ans_output::AssignmentOut {
            assignment: a,
            phase: Phase::Open,
        }]);
        assert_eq!(
            out,
            "  open     2026-12-15 17:00  1947974  DP18 - IP Plan\n"
        );
    }

    #[test]
    fn renders_every_2fa_prompt() {
        use wh_auth::MfaPrompt;
        let (lines, (summary, _)) = terminal::prompt_text(&MfaPrompt::Number("79".into()));
        assert!(
            lines.iter().any(|l| l.contains("2FA number:   79")),
            "{lines:?}"
        );
        assert_eq!(summary, "Windesheim 2FA: 79");
        let (lines, (_, body)) = terminal::prompt_text(&MfaPrompt::Approve { instructions: None });
        assert_eq!(
            lines,
            vec!["  2FA: Approve the sign-in in Microsoft Authenticator."]
        );
        assert_eq!(body, "Approve the sign-in in Microsoft Authenticator.");
        let (lines, (summary, _)) = terminal::prompt_text(&MfaPrompt::Call {
            instructions: Some("We bellen u.".into()),
        });
        assert_eq!(lines, vec!["  2FA: We bellen u."]);
        assert_eq!(summary, "Windesheim 2FA: phone call");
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
