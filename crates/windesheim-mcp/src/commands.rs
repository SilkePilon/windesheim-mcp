use std::io::Write;
use std::sync::Arc;

use wh_auth::{AdfsOptions, Endpoints};
use wh_session::{
    Config, KeyStorage, KeyringStore, Paths, SessionError, SessionManager, Source, SourceState,
    SourceStatus, normalize_account,
};

use crate::terminal::TerminalMfa;

pub type CliResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

pub(crate) fn manager(paths: &Paths) -> Result<SessionManager<KeyringStore>, SessionError> {
    let account = Config::load(paths)?
        .account()
        .ok_or(SessionError::NoAccount)?;
    Ok(SessionManager::new(
        KeyringStore::default(),
        &paths.state_dir,
        Endpoints::default(),
        account,
    ))
}

pub fn render_sources(sources: &[SourceStatus]) -> String {
    sources
        .iter()
        .map(|s| {
            let state = match &s.state {
                SourceState::Active => "active".to_owned(),
                SourceState::Renewable => "renews automatically".to_owned(),
                SourceState::LoginRequired => "login required".to_owned(),
                SourceState::Error { message } => format!("error: {message}"),
            };
            format!("  {:<13} {state}\n", s.source.as_str())
        })
        .collect()
}

/// The doctor line that says where the session key is kept.
pub fn key_storage_line(storage: KeyStorage) -> String {
    format!("Key store:  {storage}")
}

/// The MCP server on stdio. Without a usable account (none configured, or an unreadable config
/// file) it still starts; its tools then explain why. Never print to stdout here: it belongs to
/// the MCP transport.
pub async fn serve() -> CliResult {
    let paths = Paths::detect();
    let store: wh_mcp::DynStore = Arc::new(KeyringStore::default());
    let manager = match Config::load(&paths) {
        Ok(config) => config
            .account()
            .map(|account| {
                SessionManager::new(store, &paths.state_dir, Endpoints::default(), account)
            })
            .ok_or_else(|| wh_mcp::server::NO_ACCOUNT.to_owned()),
        Err(e) => Err(e.to_string()),
    };
    let opts = wh_mcp::ServerOptions {
        confirm_notifier: wh_mcp::confirm::Notifier::desktop(),
        config_dir: Some(paths.config_dir.clone()),
        ..wh_mcp::ServerOptions::default()
    };
    wh_mcp::serve_stdio(manager, opts).await
}

pub async fn setup(account: Option<String>) -> CliResult {
    let paths = Paths::detect();
    let mut config = Config::load(&paths)?;
    let account = match account {
        Some(a) => normalize_account(&a),
        None => {
            let current = config.account().unwrap_or_default();
            print!("Student number or e-mail [{current}]: ");
            std::io::stdout().flush()?;
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            let line = line.trim();
            if line.is_empty() && current.is_empty() {
                return Err("no account given".into());
            }
            if line.is_empty() {
                current
            } else {
                normalize_account(line)
            }
        }
    };
    config.account = Some(account.clone());
    config.save(&paths)?;
    println!("Account saved: {account}");

    let password =
        rpassword::prompt_password("Windesheim password (stored in your OS keychain): ")?;
    if password.is_empty() {
        return Err("no password given".into());
    }
    match manager(&paths)?.store_password(&password) {
        Err(SessionError::Keychain(e)) => {
            return Err(format!(
                "could not store the password in the OS keychain ({e}); on a system without a \
                 keychain, set WINDESHEIM_PASSWORD in the environment instead"
            )
            .into());
        }
        other => other?,
    }
    println!("Password stored in the keychain.\nNext: windesheim-mcp login");
    Ok(())
}

pub async fn login() -> CliResult {
    let m = manager(&Paths::detect())?;
    println!(
        "Logging in as {} ... the 2FA number appears below.",
        m.account()
    );
    let report = m.login(&TerminalMfa, &AdfsOptions::default()).await?;
    print!("{}", render_sources(&report));
    Ok(())
}

pub async fn status(json: bool) -> CliResult {
    let status = manager(&Paths::detect())?.status().await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&status)?);
    } else {
        println!("Account: {}", status.account);
        if let Some(t) = status.logged_in_at {
            println!(
                "Last full login: {} min ago",
                wh_auth::entra::now().saturating_sub(t) / 60
            );
        }
        print!("{}", render_sources(&status.sources));
    }
    Ok(())
}

pub async fn doctor() -> CliResult {
    let paths = Paths::detect();
    println!("Config dir: {}", paths.config_dir.display());
    println!("State dir:  {}", paths.state_dir.display());
    let m = manager(&paths)?;
    println!("Account:    {}", m.account());
    match m.credentials() {
        Ok(_) => println!("Password:   found"),
        Err(e) => println!("Password:   {e}"),
    }
    println!("{}", key_storage_line(m.key_storage()));
    let mut checks = Vec::new();
    for source in Source::ALL {
        let state = match m.ensure(source).await {
            Ok(()) => SourceState::Active,
            Err(SessionError::LoginRequired) => SourceState::LoginRequired,
            Err(e) => SourceState::Error {
                message: e.to_string(),
            },
        };
        checks.push(SourceStatus { source, state });
    }
    print!("{}", render_sources(&checks));
    Ok(())
}

pub async fn logout(forget_password: bool) -> CliResult {
    manager(&Paths::detect())?.logout(forget_password).await?;
    println!(
        "Session removed{}.",
        if forget_password {
            " and password forgotten"
        } else {
            ""
        }
    );
    Ok(())
}
