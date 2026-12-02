//! mijn.windesheim.nl: its GraphQL API (`graph-windesheim.azurewebsites.net/api/graphql`) with the
//! shared session's Entra token (spec §3.4). Queries are constants ([`graphql`]); answers are read
//! into typed wire structs that fail on a missing field this crate relies on (spec §7: never
//! guess) and turned into the tools' own shapes ([`model`]) by pure functions ([`parse`]).
//!
//! The student's role is `Student_WOS`: `testResultsOrw` and `studyPlan` answer `AUTHORIZATION`,
//! so results and progress come from the WOS queries (`studyProgressWOS`, `courseResults`,
//! `testResults`, `latestTestResults`), which take the student's `windesheimId` (from `me`).

pub mod client;
pub mod error;
pub mod graphql;
pub mod model;
pub mod parse;

pub use client::{Answer, MijnClient, Outcome};
pub use error::MijnError;
pub use model::*;
