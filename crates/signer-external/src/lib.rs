#![doc = include_str!("../README.md")]

pub use client::{Transport, pair};
pub use error::ExternalSignerError;
pub use signer::ExternalSigner;
pub use signer_source::ExternalSignerSource;

mod client;
mod error;
mod signer;
mod signer_source;
