//! Tool text for session errors and the sources' own errors, shared by every tool.

use wh_ans::AnsError;
use wh_brightspace::BsError;
use wh_mijn::MijnError;
use wh_session::{Renewal, SessionError};

/// Advice when the login lock is held by another windesheim-mcp process.
pub const OTHER_PROCESS_LOGIN: &str = "another windesheim-mcp process is logging in right now; \
finish the 2FA there (terminal or another app), then call `status`";

/// Appended whenever a silent Ans re-login happened (spec §6.3).
pub const ANS_RELOGIN_NOTICE: &str = "Note: Ans was logged in again without 2FA, which ended the \
student's Ans session in the browser.";

/// The text a tool returns for `e`. `own_login_running`: this server's own login job is running
/// (so `LoginInProgress` is ours, not another process's). Looks through the `AfterRenewal`
/// wrapper and adds [`ANS_RELOGIN_NOTICE`] when a silent Ans re-login happened first.
pub fn session_error_text(e: &SessionError, own_login_running: bool) -> String {
    let text = match e.root() {
        SessionError::LoginInProgress if own_login_running => {
            "a login is waiting for 2FA; finish it with `login_wait` (or `login_code`) first".into()
        }
        SessionError::LoginInProgress => OTHER_PROCESS_LOGIN.to_owned(),
        SessionError::SessionRenewed => "the session had expired and was renewed without 2FA, \
            but the action was not completed: run it again"
            .into(),
        SessionError::LoginRequired => {
            "login required: call `login` (the student approves it with 2FA)".into()
        }
        SessionError::SignedOut => "the site ended the session and a silent re-login did not \
            help; login required: call `login` (the student approves it with 2FA)"
            .into(),
        other => other.to_string(),
    };
    match e.renewal() {
        Renewal::SilentAnsRelogin => format!("{text} {ANS_RELOGIN_NOTICE}"),
        Renewal::None | Renewal::Silent => text,
    }
}

/// `text` with `notice` appended, unless it already says it.
pub fn with_notice(text: String, notice: Option<&str>) -> String {
    match notice {
        Some(n) if !text.contains(n) => format!("{text} {n}"),
        _ => text,
    }
}

/// [`ANS_RELOGIN_NOTICE`] when a silent Ans re-login happened (for the `notice` field of a
/// successful result).
pub fn renewal_notice(renewal: Renewal) -> Option<String> {
    match renewal {
        Renewal::SilentAnsRelogin => Some(ANS_RELOGIN_NOTICE.to_owned()),
        Renewal::None | Renewal::Silent => None,
    }
}

/// A source's own error (the session worked) as the text a tool returns.
pub trait SourceError {
    /// The text, with [`ANS_RELOGIN_NOTICE`] when a silent Ans re-login happened first.
    fn tool_text(&self, renewal: Renewal) -> String;
}

impl SourceError for AnsError {
    fn tool_text(&self, renewal: Renewal) -> String {
        ans_error_text(self, renewal)
    }
}

impl SourceError for BsError {
    fn tool_text(&self, renewal: Renewal) -> String {
        bs_error_text(self, renewal)
    }
}

impl SourceError for MijnError {
    fn tool_text(&self, renewal: Renewal) -> String {
        mijn_error_text(self, renewal)
    }
}

/// The text a tool returns for mijn.windesheim's own answer `e` (the session worked).
pub fn mijn_error_text(e: &MijnError, renewal: Renewal) -> String {
    let text = match e {
        MijnError::SiteChanged { .. } => format!(
            "{e}. mijn.windesheim changed its API; this windesheim-mcp version cannot read this \
             answer yet"
        ),
        other => other.to_string(),
    };
    match renewal_notice(renewal) {
        Some(notice) => format!("{text} {notice}"),
        None => text,
    }
}

/// The text a tool returns for Brightspace's own answer `e` (the session worked).
pub fn bs_error_text(e: &BsError, renewal: Renewal) -> String {
    let text = match e {
        BsError::SiteChanged { .. } => format!(
            "{e}. Brightspace changed its API; this windesheim-mcp version cannot read this \
             answer yet"
        ),
        other => other.to_string(),
    };
    match renewal_notice(renewal) {
        Some(notice) => format!("{text} {notice}"),
        None => text,
    }
}

/// The text a tool returns for Ans' own answer `e` (the session worked), with
/// [`ANS_RELOGIN_NOTICE`] when a silent Ans re-login happened first.
pub fn ans_error_text(e: &AnsError, renewal: Renewal) -> String {
    let text = match e {
        AnsError::SiteChanged { .. } => format!(
            "{e}. Ans changed its pages; this windesheim-mcp version cannot read this one yet"
        ),
        other => other.to_string(),
    };
    match renewal_notice(renewal) {
        Some(notice) => format!("{text} {notice}"),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(renewal: Renewal, e: SessionError) -> SessionError {
        SessionError::AfterRenewal {
            renewal,
            source: Box::new(e),
        }
    }

    #[test]
    fn login_in_progress_names_who_is_logging_in() {
        let own = session_error_text(&SessionError::LoginInProgress, true);
        assert!(own.contains("`login_wait`"), "{own}");
        let other = session_error_text(&SessionError::LoginInProgress, false);
        assert_eq!(other, OTHER_PROCESS_LOGIN);
    }

    #[test]
    fn login_required_and_signed_out_point_to_the_login_tool() {
        for e in [SessionError::LoginRequired, SessionError::SignedOut] {
            let text = session_error_text(&e, false);
            assert!(text.contains("call `login`"), "{text}");
            // tool text, not CLI advice
            assert!(!text.contains("windesheim-mcp login"), "{text}");
        }
    }

    #[test]
    fn a_renewed_session_says_to_run_the_action_again() {
        let text = session_error_text(&after(Renewal::Silent, SessionError::SessionRenewed), false);
        assert!(text.contains("run it again"), "{text}");
        assert!(!text.contains("browser"), "{text}");
    }

    #[test]
    fn a_silent_ans_relogin_is_always_reported_once() {
        let e = after(Renewal::SilentAnsRelogin, SessionError::SessionRenewed);
        let text = session_error_text(&e, false);
        assert!(text.contains("run it again"), "{text}");
        assert!(text.ends_with(ANS_RELOGIN_NOTICE), "{text}");
        assert_eq!(text.matches("browser").count(), 1, "{text}");

        let e = after(Renewal::SilentAnsRelogin, SessionError::Corrupt);
        let text = session_error_text(&e, false);
        assert!(text.starts_with("the session file is corrupt"), "{text}");
        assert!(text.ends_with(ANS_RELOGIN_NOTICE), "{text}");
    }

    #[test]
    fn an_unconfirmed_write_keeps_its_stage_text() {
        let e = AnsError::Unconfirmed("the submit request was answered, but not shown".into());
        let text = ans_error_text(&e, Renewal::None);
        assert_eq!(text, "the submit request was answered, but not shown");
    }

    #[test]
    fn ans_errors_keep_their_text_and_report_a_relogin() {
        let e = AnsError::Refused("\"DP18\" is already submitted".into());
        assert_eq!(
            ans_error_text(&e, Renewal::None),
            "\"DP18\" is already submitted"
        );
        let text = ans_error_text(&e, Renewal::SilentAnsRelogin);
        assert!(text.ends_with(ANS_RELOGIN_NOTICE), "{text}");
        let changed = AnsError::SiteChanged {
            page: "result",
            detail: "no main content".into(),
            url: "https://ans.app/results/1".into(),
            dump: None,
        };
        let text = ans_error_text(&changed, Renewal::Silent);
        assert!(
            text.contains("no main content") && text.contains("cannot read"),
            "{text}"
        );
        assert_eq!(renewal_notice(Renewal::Silent), None);
        assert_eq!(
            renewal_notice(Renewal::SilentAnsRelogin).as_deref(),
            Some(ANS_RELOGIN_NOTICE)
        );
    }

    #[test]
    fn brightspace_errors_keep_their_text() {
        let e = BsError::Forbidden("/d2l/api/le/1.98/1/content/toc (HTTP 403)".into());
        assert_eq!(
            bs_error_text(&e, Renewal::Silent),
            "Brightspace does not show the student /d2l/api/le/1.98/1/content/toc (HTTP 403)"
        );
        let changed = BsError::SiteChanged {
            what: "content",
            detail: "missing field `Modules`".into(),
            url: "https://leren.windesheim.nl/d2l/api/le/1.98/1/content/toc".into(),
        };
        let text = bs_error_text(&changed, Renewal::None);
        assert!(
            text.contains("missing field") && text.contains("cannot read"),
            "{text}"
        );
    }

    #[test]
    fn mijn_errors_keep_their_text() {
        let e = MijnError::NotAuthorized {
            what: "testResultsOrw",
        };
        assert_eq!(
            mijn_error_text(&e, Renewal::Silent),
            "mijn.windesheim does not give this student testResultsOrw (AUTHORIZATION)"
        );
        let changed = MijnError::SiteChanged {
            what: "schedule",
            detail: "missing field `schedule`".into(),
        };
        let text = mijn_error_text(&changed, Renewal::None);
        assert!(
            text.contains("missing field") && text.contains("cannot read"),
            "{text}"
        );
        let outdated = MijnError::Outdated("Je applicatie is verouderd.".into());
        assert!(mijn_error_text(&outdated, Renewal::None).contains("update"));
    }

    #[test]
    fn a_notice_is_appended_once() {
        let once = with_notice("failed".into(), Some(ANS_RELOGIN_NOTICE));
        assert_eq!(once, format!("failed {ANS_RELOGIN_NOTICE}"));
        assert_eq!(with_notice(once.clone(), Some(ANS_RELOGIN_NOTICE)), once);
        assert_eq!(with_notice("failed".into(), None), "failed");
    }

    #[test]
    fn other_errors_keep_their_own_text() {
        let text = session_error_text(&SessionError::NoPassword, false);
        assert_eq!(text, SessionError::NoPassword.to_string());
    }
}
