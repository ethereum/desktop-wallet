use alloy_consensus::{SignableTransaction, Transaction, TypedTransaction};
use alloy_eips::eip7702::Authorization;
use alloy_primitives::{Address, Bytes};
use serde::{Deserialize, Serialize, de::Error as _};
use serde_json::Value;

use crate::{JSONRPC, PairingRequest, ProtocolError, VERSION, check_envelope};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    pub method: Method,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Method {
    Pair(PairingRequest),
    SignTransaction {
        address: Address,
        /// As `SignableTransaction::encode_for_signing` writes it.
        transaction: Bytes,
    },
    SignAuthorization {
        address: Address,
        authorization: Authorization,
    },
}

#[derive(Serialize, Deserialize)]
struct Wire {
    jsonrpc: String,
    version: u32,
    id: u64,
    method: String,
    #[serde(default)]
    params: Value,
}

impl Request {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        #[expect(
            clippy::expect_used,
            clippy::missing_panics_doc,
            reason = "every request serializes"
        )]
        self.to_json().expect("a request serializes to JSON")
    }

    fn to_json(&self) -> Result<Vec<u8>, serde_json::Error> {
        let wire = Wire {
            jsonrpc: JSONRPC.to_owned(),
            version: VERSION,
            id: self.id,
            method: self.method.name().to_owned(),
            params: self.method.params()?,
        };
        serde_json::to_vec(&wire)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        let wire: Wire = serde_json::from_slice(bytes)?;
        check_envelope(wire.id, wire.jsonrpc, wire.version)?;
        let method = Method::from_wire(&wire.method, wire.params).map_err(|source| {
            ProtocolError::InvalidParams {
                id: wire.id,
                method: wire.method.clone(),
                source,
            }
        })?;
        let method = method.ok_or(ProtocolError::UnknownMethod {
            id: wire.id,
            method: wire.method,
        })?;
        Ok(Self {
            id: wire.id,
            method,
        })
    }
}

impl Method {
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Pair(_) => "edw_pair",
            Self::SignTransaction { .. } => "edw_signTransaction",
            Self::SignAuthorization { .. } => "edw_signAuthorization",
        }
    }

    fn from_wire(name: &str, params: Value) -> Result<Option<Self>, serde_json::Error> {
        let method = match name {
            "edw_pair" => {
                let (request,) = serde_json::from_value(params)?;
                Self::Pair(request)
            }
            "edw_signTransaction" => {
                let (address, transaction): (Address, Bytes) = serde_json::from_value(params)?;
                check_transaction(&transaction)?;
                Self::SignTransaction {
                    address,
                    transaction,
                }
            }
            "edw_signAuthorization" => {
                let (address, authorization): (Address, Authorization) =
                    serde_json::from_value(params)?;
                // Chain id 0 would delegate the address on every chain.
                if authorization.chain_id.is_zero() {
                    return Err(serde_json::Error::custom(
                        "an authorization for chain id 0 is refused",
                    ));
                }
                Self::SignAuthorization {
                    address,
                    authorization,
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(method))
    }

    fn params(&self) -> Result<Value, serde_json::Error> {
        match self {
            Self::Pair(request) => serde_json::to_value((request,)),
            Self::SignTransaction {
                address,
                transaction,
            } => serde_json::to_value((address, transaction)),
            Self::SignAuthorization {
                address,
                authorization,
            } => serde_json::to_value((address, authorization)),
        }
    }
}

fn check_transaction(bytes: &[u8]) -> Result<(), serde_json::Error> {
    let transaction =
        TypedTransaction::decode_unsigned(&mut &*bytes).map_err(serde_json::Error::custom)?;
    // alloy also decodes some bytes that are no signing form.
    if transaction.encoded_for_signing() != bytes {
        return Err(serde_json::Error::custom(
            "the transaction is not in its signing form",
        ));
    }
    if transaction.chain_id().is_none() {
        return Err(serde_json::Error::custom(
            "a transaction without a chain id is refused",
        ));
    }
    Ok(())
}
