use alloy_eips::eip2718::Eip2718Error;
use alloy_primitives::{Address, U256};
use edw_signer_protocol::{ErrorObject, PairingError, ProtocolError, Response};

#[derive(Debug, thiserror::Error)]
pub enum RequestError {
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error("unreadable transaction: {0}")]
    Transaction(#[from] Eip2718Error),
    #[error("only profile 0 can be paired")]
    UnsupportedProfiles { id: u64 },
    #[error("unknown network {chain_id}")]
    UnknownNetwork { id: u64, chain_id: U256 },
    #[error("{address} is not an address of this seed")]
    UnknownAddress { id: u64, address: Address },
    #[error("could not derive a key: {0}")]
    Derivation(#[from] bip32::Error),
    #[error(transparent)]
    Pairing(#[from] PairingError),
    #[error("could not sign: {0}")]
    Signing(#[from] alloy_signer::Error),
}

impl RequestError {
    /// `None` when the request was malformed or the fault is the signer's.
    #[must_use]
    pub fn reply(&self) -> Option<Vec<u8>> {
        let (id, code) = match self {
            Self::Protocol(ProtocolError::UnknownMethod { id, .. }) => {
                (*id, ErrorObject::UNSUPPORTED_METHOD)
            }
            Self::Protocol(
                ProtocolError::JsonRpc { id, .. }
                | ProtocolError::Version { id, .. }
                | ProtocolError::InvalidParams { id, .. },
            )
            | Self::UnsupportedProfiles { id }
            | Self::UnknownNetwork { id, .. }
            | Self::UnknownAddress { id, .. } => (*id, ErrorObject::INVALID_PARAMS),
            _ => return None,
        };
        let outcome: Result<(), _> = Err(ErrorObject::new(code, self.to_string()));
        Response { id, outcome }.encode().ok()
    }
}
