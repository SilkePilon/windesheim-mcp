//! Ans (ans.app): pure HTML parsers (spec §3.2, §4: `fn(&str) -> Result<T, ParseError>`) and, in
//! later modules, a client on the shared session.

pub mod error;
pub mod model;
pub mod parse;
pub mod when;

pub use error::ParseError;
pub use model::*;
