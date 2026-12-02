//! Ans (ans.app): pure HTML parsers (spec §3.2, §4: `fn(&str) -> Result<T, ParseError>`) and a
//! client on the shared session (`SessionManager::with_session`).

pub mod client;
pub mod download;
pub mod error;
pub mod model;
pub mod parse;
pub mod upload;
pub mod when;

pub use client::{AnsClient, Answer, Outcome, UNIVERSITY};
pub use error::{AnsError, ParseError};
pub use model::*;
