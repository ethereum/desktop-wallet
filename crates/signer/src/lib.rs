#![doc = include_str!("../README.md")]

mod ecdsa;
pub use ecdsa::EcdsaSigner;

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
    pub fn rejected() -> Self {
        SignerError::Rejected
    }

    pub fn unsupported() -> Self {
        SignerError::Unsupported
    }

    pub fn other<E: std::error::Error + Send + Sync + 'static>(err: E) -> Self {
        SignerError::Other(Box::new(err))
    }
}
