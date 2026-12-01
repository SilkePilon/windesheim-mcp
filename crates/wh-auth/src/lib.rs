//! Browser-free Windesheim login: ADFS (sts.windesheim.nl) with Azure MFA, SURFconext, Ans,
//! Brightspace and Microsoft Entra (mijn.windesheim.nl).

pub mod adfs;
pub mod adfs_page;
pub mod dump;
pub mod endpoints;
pub mod entra;
mod entra_mfa;
pub mod error;
pub mod sites;

pub use adfs::{AdfsOptions, Credentials, MfaHandler, MfaPrompt, Mode, NoInteraction};
pub use adfs_page::{AdfsPage, classify, mfa_complete};
pub use dump::PageDump;
pub use endpoints::{Endpoints, EntraClient, is_adfs};
pub use entra::TokenSet;
pub use error::AuthError;
