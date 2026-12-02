//! How each source fared in an aggregated call.

use wh_session::{Renewal, SessionError};

use crate::item::{Item, Origin};

/// Why one part of an aggregated call has no answer.
#[derive(Debug)]
pub enum Failure {
    /// No working session (login required, lock busy, …).
    Session(SessionError),
    Ans(wh_ans::AnsError),
    Brightspace(wh_brightspace::BsError),
    Mijn(wh_mijn::MijnError),
}

impl Failure {
    /// Only a new login with 2FA helps.
    pub fn login_required(&self) -> bool {
        matches!(
            self,
            Failure::Session(e)
                if matches!(e.root(), SessionError::LoginRequired | SessionError::SignedOut)
        )
    }
}

/// One read of an aggregated call (`ans` `assignments`, `brightspace` `calendar`, …).
#[derive(Debug)]
pub struct SourceRun {
    pub source: Origin,
    pub part: &'static str,
    pub renewal: Renewal,
    /// `None`: the read worked.
    pub failure: Option<Failure>,
}

/// An aggregated call's items and every read it made.
#[derive(Debug)]
pub struct Gathered {
    pub items: Vec<Item>,
    pub runs: Vec<SourceRun>,
}

/// The value of a source's answer, recording the run: a session problem or the source's own
/// error is a failed run (and `None`), never an error of the whole call.
pub fn record<T, E>(
    runs: &mut Vec<SourceRun>,
    source: Origin,
    part: &'static str,
    outcome: wh_session::Outcome<T, E>,
    wrap: fn(E) -> Failure,
) -> Option<T> {
    let (value, renewal, failure) = match outcome {
        Err(e) => (None, e.renewal(), Some(Failure::Session(e))),
        Ok(answer) => match answer.result {
            Ok(v) => (Some(v), answer.renewal, None),
            Err(e) => (None, answer.renewal, Some(wrap(e))),
        },
    };
    runs.push(SourceRun {
        source,
        part,
        renewal,
        failure,
    });
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_read_is_recorded_not_returned() {
        let mut runs = Vec::new();
        let ok: wh_session::Outcome<u8, wh_mijn::MijnError> = Ok(wh_session::Answer {
            result: Ok(1),
            renewal: Renewal::Silent,
        });
        assert_eq!(
            record(&mut runs, Origin::Mijn, "news", ok, Failure::Mijn),
            Some(1)
        );
        let gone: wh_session::Outcome<u8, wh_mijn::MijnError> = Err(SessionError::LoginRequired);
        assert_eq!(
            record(&mut runs, Origin::Mijn, "news", gone, Failure::Mijn),
            None
        );
        assert!(runs[0].failure.is_none() && runs[0].renewal == Renewal::Silent);
        assert!(runs[1].failure.as_ref().unwrap().login_required());
    }
}
