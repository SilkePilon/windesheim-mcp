//! 2FA in the terminal: print the number (and a desktop notification), read a code from stdin.

use std::io::Write;

use wh_auth::MfaHandler;

pub struct TerminalMfa;

impl MfaHandler for TerminalMfa {
    fn on_number(&self, number: &str) {
        println!();
        println!("  ┌──────────────────────────────┐");
        println!("  │   2FA number:  {number:>3}           │");
        println!("  └──────────────────────────────┘");
        println!("  Open Microsoft Authenticator, enter {number} and approve (within ~60 s).");
        println!();
        let _ = notify_rust::Notification::new()
            .summary(&format!("Windesheim 2FA: {number}"))
            .body(&format!(
                "Enter {number} in Microsoft Authenticator and approve."
            ))
            .show();
    }

    async fn ask_code(&self) -> Option<String> {
        println!("Windesheim asks for a verification code (6 digits from your authenticator app).");
        tokio::task::spawn_blocking(|| {
            print!("Code: ");
            std::io::stdout().flush().ok();
            let mut line = String::new();
            match std::io::stdin().read_line(&mut line) {
                Ok(n) if n > 0 => Some(line.trim().to_owned()),
                _ => None,
            }
        })
        .await
        .ok()
        .flatten()
    }
}
