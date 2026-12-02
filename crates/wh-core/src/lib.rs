//! Cross-source logic (spec §4, §5): one item shape for every source ([`item`]), merging and
//! de-duplication ([`merge`]), the "last seen" markers of `whats_new` ([`seen`]), the local
//! search index ([`search`]) and how each
//! source fared in an aggregated call ([`run`]). An aggregated call never fails as a whole
//! because one source failed: every source reports `ok`, `error` or `login_required` on its own.

pub mod core;
pub mod item;
pub mod merge;
pub mod run;
pub mod search;
pub mod seen;
pub mod store;

pub use crate::core::{Core, Deadlines, WhatsNew};
pub use item::{Item, Kind, Origin};
pub use run::{Failure, Gathered, SourceRun};
pub use search::{Doc, DocKind, Hit, Search};
pub use seen::Seen;
