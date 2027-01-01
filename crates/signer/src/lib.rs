#![doc = include_str!("../README.md")]

pub use ecdsa::EcdsaSigner;
pub use signer_source::SignerSource;

mod ecdsa;
mod signer_source;

#[derive(Debug, thiserror::Error)]
pub enum SignerError {
    #[error("declined on the signer")]
    Rejected,
    #[error("unsupported operation")]
    Unsupported,
    #[error(transparent)]
    Other(Box<dyn std::error::Error + Send + Sync>),
}

impl SignerError {
    #[must_use]
    pub fn rejected() -> Self {
        SignerError::Rejected
    }

    #[must_use]
    pub fn unsupported() -> Self {
        SignerError::Unsupported
    }

    #[must_use]
    pub fn other<E: std::error::Error + Send + Sync + 'static>(err: E) -> Self {
        SignerError::Other(Box::new(err))
    }
}
