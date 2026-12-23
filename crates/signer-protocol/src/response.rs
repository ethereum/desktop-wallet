use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{JSONRPC, ProtocolError, VERSION, check_envelope};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response<T> {
    pub id: u64,
    pub outcome: Result<T, ErrorObject>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorObject {
    pub code: i64,
    pub message: String,
}

/// The result and error stay raw JSON until the envelope is checked, so a newer version fails
/// as `Version` rather than `Malformed`.
#[derive(Serialize, Deserialize)]
struct Wire<R = Value, E = Value> {
    jsonrpc: String,
    version: u32,
    id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<R>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<E>,
}

impl<T: Serialize> Response<T> {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let (result, error) = match &self.outcome {
            Ok(result) => (Some(result), None),
            Err(error) => (None, Some(error)),
        };
        let wire = Wire {
            jsonrpc: JSONRPC.to_owned(),
            version: VERSION,
            id: self.id,
            result,
            error,
        };
        Ok(serde_json::to_vec(&wire)?)
    }
}

impl<T: DeserializeOwned> Response<T> {
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        let wire: Wire = serde_json::from_slice(bytes)?;
        check_envelope(wire.id, wire.jsonrpc, wire.version)?;
        let outcome = match (wire.result, wire.error) {
            (Some(result), None) => Ok(serde_json::from_value(result)?),
            (None, Some(error)) => Err(serde_json::from_value(error)?),
            _ => return Err(ProtocolError::Outcome),
        };
        Ok(Self {
            id: wire.id,
            outcome,
        })
    }
}

impl ErrorObject {
    pub const INVALID_REQUEST: i64 = -32600;
    pub const INVALID_PARAMS: i64 = -32602;
    // From EIP-1193.
    pub const UNSUPPORTED_METHOD: i64 = 4200;
    pub const USER_REJECTED: i64 = 4001;

    #[must_use]
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
