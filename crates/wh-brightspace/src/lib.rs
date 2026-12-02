//! Brightspace (leren.windesheim.nl): the Valence REST API on the shared session's cookies
//! (spec §3.3). Valence answers are read into typed structs ([`valence`]) that ignore fields this
//! crate does not use and fail on a missing field it relies on (spec §7: never guess); they are
//! turned into the tools' own shapes ([`model`]) by pure functions ([`parse`]).

pub mod client;
pub mod download;
pub mod error;
pub mod model;
pub mod parse;
pub mod submit;
pub mod valence;

pub use client::{Answer, BsClient, LE, LP, Outcome};
pub use error::{BsError, ParseError};
pub use model::*;
