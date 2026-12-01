#![allow(dead_code)]

use std::sync::Mutex;
use std::time::Duration;

use wh_auth::adfs::{AdfsOptions, MfaHandler, MfaPrompt};
use wiremock::ResponseTemplate;

/// Load a fixture and point its absolute URLs at the mock server.
pub fn fixture(name: &str, base: &str) -> String {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    raw.replace("https://sts.windesheim.nl:443", base)
        .replace("__BASE__", base)
}

pub fn html(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/html; charset=utf-8")
        .set_body_string(body)
}

pub fn redirect(to: &str) -> ResponseTemplate {
    ResponseTemplate::new(302).insert_header("location", to)
}

#[derive(Default)]
pub struct Recorder {
    pub prompts: Mutex<Vec<MfaPrompt>>,
    /// Codes handed out last-first (`pop`).
    pub codes: Mutex<Vec<String>>,
    /// The instructions passed with every code request.
    pub asked: Mutex<Vec<Option<String>>>,
}

impl Recorder {
    /// The numbers among the prompts, in order.
    pub fn numbers(&self) -> Vec<String> {
        self.prompts
            .lock()
            .unwrap()
            .iter()
            .filter_map(|p| match p {
                MfaPrompt::Number(n) => Some(n.clone()),
                _ => None,
            })
            .collect()
    }
}

impl MfaHandler for Recorder {
    fn on_prompt(&self, prompt: &MfaPrompt) {
        self.prompts.lock().unwrap().push(prompt.clone());
    }

    async fn ask_code(&self, instructions: Option<&str>) -> Option<String> {
        self.asked
            .lock()
            .unwrap()
            .push(instructions.map(str::to_owned));
        self.codes.lock().unwrap().pop()
    }
}

pub fn fast() -> AdfsOptions {
    AdfsOptions {
        poll_interval: Duration::from_millis(10),
        timeout: Duration::from_secs(5),
        max_code_attempts: 3,
    }
}

pub fn creds() -> wh_auth::adfs::Credentials {
    wh_auth::adfs::Credentials {
        username: "s1234567@student.windesheim.nl".into(),
        password: "pw".into(),
    }
}
