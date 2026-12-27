use alloy_primitives::Address;
use edw_signer::SignerError;
use edw_signer_protocol::{ErrorObject, ProtocolError};

#[derive(Debug, thiserror::Error)]
pub enum ExternalSignerError {
    #[error("the external signer could not be reached: {0}")]
    Transport(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("unreadable reply from the external signer: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("the reply answers another request")]
    OtherRequest,
    #[error("the external signer refused with code {}: {:?}", .0.code, .0.message)]
    Refused(ErrorObject),
    #[error("the external signer paired other profiles than {requested:?}")]
    OtherProfiles { requested: Vec<u32> },
    #[error("profile {0} is not paired with the external signer")]
    UnpairedProfile(u32),
    #[error("the signature is not from {expected} over what was sent")]
    WrongSignature { expected: Address },
}

impl From<ExternalSignerError> for SignerError {
    fn from(error: ExternalSignerError) -> Self {
        match error {
            ExternalSignerError::Refused(ErrorObject {
                code: ErrorObject::USER_REJECTED,
                ..
            }) => Self::Rejected,
            ExternalSignerError::Refused(ErrorObject {
                code: ErrorObject::UNSUPPORTED_METHOD,
                ..
            }) => Self::Unsupported,
            error => Self::other(error),
        }
    }
}
