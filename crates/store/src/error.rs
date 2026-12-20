use crate::{
    BackendError,
    encrypted::{KeystoreError, STORE_VERSION},
};

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    #[error(transparent)]
    Backend(#[from] BackendError),
    #[error(transparent)]
    Keystore(#[from] KeystoreError),
    #[error("store is already initialized")]
    AlreadyInitialized,
    #[error("store is not initialized")]
    NotInitialized,
    #[error("record is corrupt or was written for a different key")]
    Corrupt,
    #[error("unsupported format version {0}, expected {STORE_VERSION}")]
    UnsupportedVersion(u8),
    #[error("key derivation failed")]
    KeyDerivation,
    #[error("serialization error: {0}")]
    Serialization(#[from] postcard::Error),
}
