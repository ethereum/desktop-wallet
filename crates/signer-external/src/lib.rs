#![doc = include_str!("../README.md")]

pub use client::{Transport, pair};
pub use error::ExternalSignerError;
pub use signer::ExternalSigner;

mod client;
mod error;
mod signer;
