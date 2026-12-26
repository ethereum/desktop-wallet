use alloy_primitives::Address;
use edw_signer::SignerError;
use edw_signer_protocol::{ErrorObject, ProtocolError};

#[derive(Debug, thiserror::Error)]
pub enum PhoneError {
    #[error("the phone could not be reached: {0}")]
    Transport(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("unreadable reply from the phone: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("the reply answers another request")]
    OtherRequest,
    #[error("the phone refused with code {}: {:?}", .0.code, .0.message)]
    Refused(ErrorObject),
    #[error("the phone paired other profiles than {requested:?}")]
    OtherProfiles { requested: Vec<u32> },
    #[error("the signature is not from {expected} over what was sent")]
    WrongSignature { expected: Address },
}

impl From<PhoneError> for SignerError {
    fn from(error: PhoneError) -> Self {
        match error {
            PhoneError::Refused(ErrorObject {
                code: ErrorObject::USER_REJECTED,
                ..
            }) => Self::Rejected,
            PhoneError::Refused(ErrorObject {
                code: ErrorObject::UNSUPPORTED_METHOD,
                ..
            }) => Self::Unsupported,
            error => Self::other(error),
        }
    }
}
