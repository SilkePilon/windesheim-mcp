//! How each source fared in an aggregated call.
//!
//! Reads are short-circuited: after a lock timeout no further read of any source is tried (they
//! all wait for the same session lock), and after a read that needs a new login no further read
//! of that source is tried. Each skipped read is still a run, with the same kind of failure.

use std::future::Future;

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
    /// The list was not read now but kept from an earlier read in this process (Unix seconds of
    /// that read).
    pub cached_at: Option<i64>,
    /// How old the kept list was when it was used (seconds).
    pub age_s: Option<i64>,
}

/// An aggregated call's items and every read it made.
#[derive(Debug)]
pub struct Gathered {
    pub items: Vec<Item>,
    pub runs: Vec<SourceRun>,
    /// Remarks about the answer (e.g. a source list that was cut, markers that were reset).
    pub notes: Vec<String>,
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
        cached_at: None,
        age_s: None,
    });
    value
}

/// Why a read of `source` is not tried at all: an earlier read of any source ran into the lock
/// timeout, or an earlier read of `source` needs a new login.
fn skipped(runs: &[SourceRun], source: Origin) -> Option<Failure> {
    for r in runs {
        if let Some(Failure::Session(e)) = &r.failure
            && let SessionError::LockTimeout(lock) = e.root()
        {
            return Some(Failure::Session(SessionError::LockTimeout(lock.clone())));
        }
    }
    runs.iter()
        .any(|r| r.source == source && r.failure.as_ref().is_some_and(Failure::login_required))
        .then_some(Failure::Session(SessionError::LoginRequired))
}

/// [`record`] the answer of `read`, unless an earlier run makes it pointless (see
/// [`skipped`]): then `read` is never started and the skipped read is a failed run.
pub async fn read<T, E>(
    runs: &mut Vec<SourceRun>,
    source: Origin,
    part: &'static str,
    read: impl Future<Output = wh_session::Outcome<T, E>>,
    wrap: fn(E) -> Failure,
) -> Option<T> {
    if let Some(failure) = skipped(runs, source) {
        runs.push(SourceRun {
            source,
            part,
            renewal: Renewal::None,
            failure: Some(failure),
            cached_at: None,
            age_s: None,
        });
        return None;
    }
    record(runs, source, part, read.await, wrap)
}

/// A list kept from a read at `at` is used at `now` (Unix seconds): a run that worked, with its
/// time and age.
pub fn cached(runs: &mut Vec<SourceRun>, source: Origin, part: &'static str, at: i64, now: i64) {
    runs.push(SourceRun {
        source,
        part,
        renewal: Renewal::None,
        failure: None,
        cached_at: Some(at),
        age_s: Some(now - at),
    });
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

    async fn never() -> wh_session::Outcome<u8, wh_mijn::MijnError> {
        panic!("this read must be skipped")
    }

    async fn ok() -> wh_session::Outcome<u8, wh_mijn::MijnError> {
        Ok(wh_session::Answer {
            result: Ok(7),
            renewal: Renewal::None,
        })
    }

    #[tokio::test]
    async fn after_a_login_is_needed_the_rest_of_that_source_is_skipped() {
        let mut runs = Vec::new();
        let gone: wh_session::Outcome<u8, wh_mijn::MijnError> = Err(SessionError::SignedOut);
        record(&mut runs, Origin::Mijn, "results", gone, Failure::Mijn);
        assert_eq!(
            read(&mut runs, Origin::Mijn, "news", never(), Failure::Mijn).await,
            None
        );
        assert!(runs[1].failure.as_ref().unwrap().login_required());
        assert_eq!(runs[1].part, "news");
        // another source is still read
        assert_eq!(
            read(&mut runs, Origin::Ans, "results", ok(), Failure::Mijn).await,
            Some(7)
        );
        assert!(runs[2].failure.is_none());
    }

    #[tokio::test]
    async fn after_a_lock_timeout_every_read_is_skipped() {
        let mut runs = Vec::new();
        let busy: wh_session::Outcome<u8, wh_mijn::MijnError> =
            Err(SessionError::LockTimeout("session.lock".into()));
        record(&mut runs, Origin::Ans, "results", busy, Failure::Mijn);
        for source in [Origin::Ans, Origin::Brightspace, Origin::Mijn] {
            assert_eq!(
                read(&mut runs, source, "x", never(), Failure::Mijn).await,
                None
            );
        }
        assert_eq!(runs.len(), 4);
        assert!(runs.iter().all(|r| matches!(
            r.failure,
            Some(Failure::Session(SessionError::LockTimeout(_)))
        )));
    }

    #[test]
    fn a_kept_list_is_a_run_with_its_time() {
        let mut runs = Vec::new();
        cached(&mut runs, Origin::Ans, "assignments", 42, 50);
        assert_eq!((runs[0].cached_at, runs[0].age_s), (Some(42), Some(8)));
        assert!(runs[0].failure.is_none());
    }
}
