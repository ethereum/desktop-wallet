#![doc = include_str!("../README.md")]

pub use client::{Transport, pair};
pub use error::PhoneError;
pub use signer::PhoneSigner;

mod client;
mod error;
mod signer;
