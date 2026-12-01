//! 2FA in the terminal: print what to do (and a desktop notification), read a code from stdin.

use std::io::Write;

use wh_auth::{MfaHandler, MfaPrompt};

pub struct TerminalMfa;

/// The lines shown for a prompt, and the notification's (summary, body).
pub fn prompt_text(prompt: &MfaPrompt) -> (Vec<String>, (String, String)) {
    match prompt {
        MfaPrompt::Number(number) => (
            vec![
                String::new(),
                "  ┌──────────────────────────────┐".into(),
                format!("  │   2FA number:  {number:>3}           │"),
                "  └──────────────────────────────┘".into(),
                format!(
                    "  Open Microsoft Authenticator, enter {number} and approve (within ~60 s)."
                ),
                String::new(),
            ],
            (
                format!("Windesheim 2FA: {number}"),
                format!("Enter {number} in Microsoft Authenticator and approve."),
            ),
        ),
        MfaPrompt::Approve { instructions } => {
            let text = instructions
                .clone()
                .unwrap_or_else(|| "Approve the sign-in in Microsoft Authenticator.".into());
            (
                vec![format!("  2FA: {text}")],
                ("Windesheim 2FA".into(), text),
            )
        }
        MfaPrompt::Call { instructions } => {
            let text = instructions
                .clone()
                .unwrap_or_else(|| "Answer the call from Microsoft and press #.".into());
            (
                vec![format!("  2FA: {text}")],
                ("Windesheim 2FA: phone call".into(), text),
            )
        }
    }
}

impl MfaHandler for TerminalMfa {
    fn on_prompt(&self, prompt: &MfaPrompt) {
        let (lines, (summary, body)) = prompt_text(prompt);
        for line in lines {
            println!("{line}");
        }
        let _ = notify_rust::Notification::new()
            .summary(&summary)
            .body(&body)
            .show();
    }

    async fn ask_code(&self, instructions: Option<&str>) -> Option<String> {
        println!(
            "Windesheim asks for a verification code: {}",
            instructions.unwrap_or("6 digits from your authenticator app, hardware token or SMS")
        );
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
