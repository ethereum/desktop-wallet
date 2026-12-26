#![doc = include_str!("../README.md")]

pub use pairing::{Pairing, PairingError, PairingRequest, ProfileKey};
pub use request::{Method, Request};
pub use response::{ErrorObject, Response};
pub use signature::EcdsaSignature;

mod pairing;
mod request;
mod response;
mod signature;

pub const VERSION: u32 = 1;

const JSONRPC: &str = "2.0";

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("malformed message: {0}")]
    Malformed(#[from] serde_json::Error),
    #[error("jsonrpc version `{found:?}` is not supported")]
    JsonRpc { id: u64, found: String },
    #[error("protocol version {found} is not supported")]
    Version { id: u64, found: u32 },
    #[error("a response holds exactly one of `result` and `error`")]
    Outcome,
    #[error("unknown method `{method}`")]
    UnknownMethod { id: u64, method: String },
    #[error("invalid params for `{method}`: {source}")]
    InvalidParams {
        id: u64,
        method: String,
        source: serde_json::Error,
    },
}

fn check_envelope(id: u64, jsonrpc: String, version: u32) -> Result<(), ProtocolError> {
    if jsonrpc != JSONRPC {
        return Err(ProtocolError::JsonRpc { id, found: jsonrpc });
    }
    if version != VERSION {
        return Err(ProtocolError::Version { id, found: version });
    }
    Ok(())
}
