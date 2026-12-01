//! The MCP server (rmcp, stdio): session tools (`login`, `login_wait`, `login_code`, `status`,
//! `logout`). Source tools follow in later phases.

pub mod errors;
pub mod job;
pub mod output;
pub mod server;

use std::sync::Arc;

pub use server::{INSTRUCTIONS, ServerOptions, WhServer, serve_stdio};

/// The secret store the server's session manager uses (the OS keychain, or memory in tests).
pub type DynStore = Arc<dyn wh_session::SecretStore>;
/// The session manager the server shares with its login job.
pub type Manager = wh_session::SessionManager<DynStore>;
