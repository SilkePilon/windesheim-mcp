//! Credentials, the encrypted shared session, and the re-authentication ladder (spec §6).

pub mod answer;
pub mod debug;
pub mod download;
pub mod error;
pub mod manager;
pub mod paths;
pub mod secrets;
pub mod store;
pub mod write;

pub use answer::{Answer, Outcome, PageProblem, Step, after_renewal, most, same_origin};
pub use error::SessionError;
pub use manager::{
    KeyStorage, Renewal, SessionManager, Site, Source, SourceState, SourceStatus, Status,
    password_from,
};
pub use paths::{Config, Paths, normalize_account};
pub use secrets::{KeyringStore, MemoryStore, SESSION_KEY, SecretStore, password_key};
pub use store::{KeyFile, LockGuard, LoginLock, SessionData, SessionFile};
pub use write::{SiteError, after_write};
