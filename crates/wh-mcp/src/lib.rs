//! The MCP server (rmcp, stdio): session tools (`login`, `login_wait`, `login_code`, `status`,
//! `logout`) and Ans tools (`ans_courses`, `ans_assignments`, `ans_result`, `ans_download`, and
//! the confirmed writes `ans_upload` and `ans_submit`). Each source has its own tool router; the
//! server combines them.

pub mod ans_output;
pub mod ans_tools;
pub mod confirm;
pub mod errors;
pub mod job;
pub mod output;
pub mod server;
pub mod writes;

use std::sync::Arc;

pub use server::{INSTRUCTIONS, ServerOptions, WhServer, serve_stdio};

/// The secret store the server's session manager uses (the OS keychain, or memory in tests).
pub type DynStore = Arc<dyn wh_session::SecretStore>;
/// The session manager the server shares with its login job.
pub type Manager = wh_session::SessionManager<DynStore>;
