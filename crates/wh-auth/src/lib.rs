//! Browser-free Windesheim login: ADFS (sts.windesheim.nl) with Azure MFA, SURFconext, Ans,
//! Brightspace and Microsoft Entra (mijn.windesheim.nl).

pub mod adfs_page;
pub mod endpoints;
pub mod error;

pub use adfs_page::{AdfsPage, classify};
pub use endpoints::{Endpoints, EntraClient, is_adfs};
pub use error::AuthError;
