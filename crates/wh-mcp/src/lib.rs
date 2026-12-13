//! The MCP server (rmcp, stdio): session tools (`login`, `login_wait`, `login_code`, `status`,
//! `logout`), Ans tools (`ans_courses`, `ans_assignments`, `ans_result`, `ans_download`, and
//! the write `ans_upload` and the confirmed write `ans_submit`) and Brightspace tools (`bs_courses`,
//! `bs_content`, `bs_assignments`, `bs_grades`, `bs_announcements`, `bs_calendar`,
//! `bs_download`, and the confirmed write `bs_submit`) and mijn.windesheim tools (`schedule`,
//! `study_progress`, `official_results`, `mijn_news`), and the cross-source tools `deadlines`,
//! `whats_new` and `search` with the prompts `weekplanning` and `feedback_samenvatting`. Each
//! source has its own tool router; the server combines them.

pub mod ans_output;
pub mod ans_tools;
pub mod bs_output;
pub mod bs_tools;
pub mod confirm;
pub mod core_output;
pub mod core_tools;
pub mod downloads;
pub mod errors;
pub mod job;
pub mod mijn_output;
pub mod mijn_tools;
pub mod output;
pub mod prompts;
pub mod server;
pub mod writes;

use std::sync::Arc;

pub use server::{INSTRUCTIONS, ServerOptions, WhServer, serve_stdio};

/// The secret store the server's session manager uses (the OS keychain, or memory in tests).
pub type DynStore = Arc<dyn wh_session::SecretStore>;
/// The session manager the server shares with its login job.
pub type Manager = wh_session::SessionManager<DynStore>;
