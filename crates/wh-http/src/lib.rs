//! HTTP client and HTML form helpers shared by all windesheim-mcp crates.

pub mod forms;

pub use forms::{AUTOPOST_FIELDS, Form, find_autopost, parse_forms, text_of};
