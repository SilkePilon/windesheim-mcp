//! The shared skeleton of a write: once the first write request of an action was sent, nothing
//! may be reported as "run it again".

pub use wh_http::SiteError;

use crate::answer::Step;
use crate::error::SessionError;

/// After the first write request of an action every failure of a later step (also a sign-out)
/// becomes [`SiteError::unconfirmed`] naming `what` (what happened and what to check), except
/// an error that already says what happened ([`SiteError::stands_after_write`]).
pub fn after_write<T, E: SiteError>(step: Step<T, E>, what: &str) -> Step<T, E> {
    let cause = match step {
        Ok(Ok(v)) => return Ok(Ok(v)),
        Ok(Err(e)) if e.stands_after_write() => return Ok(Err(e)),
        Ok(Err(e)) => e.to_string(),
        Err(SessionError::SignedOut) => format!("{} ended the session", E::SITE),
        Err(e) => e.to_string(),
    };
    Ok(Err(E::unconfirmed(format!("{what}: {cause}"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    enum TestError {
        Refused(String),
        Unconfirmed(String),
        Other(String),
    }

    impl std::fmt::Display for TestError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::Refused(m) | Self::Unconfirmed(m) | Self::Other(m) => f.write_str(m),
            }
        }
    }

    impl SiteError for TestError {
        const SITE: &'static str = "Testsite";
        fn refused(m: String) -> Self {
            Self::Refused(m)
        }
        fn io(m: String) -> Self {
            Self::Other(m)
        }
        fn upstream(status: u16, url: String) -> Self {
            Self::Other(format!("HTTP {status} for {url}"))
        }
        fn unconfirmed(m: String) -> Self {
            Self::Unconfirmed(m)
        }
        fn stands_after_write(&self) -> bool {
            matches!(self, Self::Refused(_) | Self::Unconfirmed(_))
        }
    }

    #[test]
    fn errors_after_a_write_are_unconfirmed_unless_they_say_what_happened() {
        let e = after_write::<(), TestError>(Err(SessionError::SignedOut), "sent")
            .unwrap()
            .unwrap_err();
        assert_eq!(
            e,
            TestError::Unconfirmed("sent: Testsite ended the session".into())
        );
        let e = after_write::<(), _>(Ok(Err(TestError::upstream(500, "u".into()))), "sent")
            .unwrap()
            .unwrap_err();
        assert_eq!(e, TestError::Unconfirmed("sent: HTTP 500 for u".into()));
        let e = after_write::<(), _>(Ok(Err(TestError::Refused("no".into()))), "sent")
            .unwrap()
            .unwrap_err();
        assert_eq!(e, TestError::Refused("no".into()));
        let e = after_write::<(), _>(Ok(Err(TestError::Unconfirmed("?".into()))), "sent")
            .unwrap()
            .unwrap_err();
        assert_eq!(e, TestError::Unconfirmed("?".into()));
        assert_eq!(
            after_write::<u8, TestError>(Ok(Ok(1)), "sent")
                .unwrap()
                .unwrap(),
            1
        );
    }
}
