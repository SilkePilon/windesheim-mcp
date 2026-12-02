//! HTTP client and HTML form helpers shared by all windesheim-mcp crates.

pub mod client;
pub mod clock;
pub mod download;
pub mod files;
pub mod forms;
pub mod site_error;

pub use client::{
    CookieJar, Http, HttpError, Page, USER_AGENT, cookie_names, jar_from_json, jar_to_json,
    safe_url,
};
pub use forms::{AUTOPOST_FIELDS, Form, find_autopost, parse_forms, text_of};
pub use site_error::{SiteError, short_body};
