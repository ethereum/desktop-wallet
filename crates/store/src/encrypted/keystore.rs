use serde::{Deserialize, Serialize};

use super::sealing::{DataKey, STORE_VERSION};
use crate::StoreError;

pub const HEADER_KEY: &[u8] = b"edw:keystore:v1";
pub const HEADER_MAGIC: &[u8; 8] = b"EDWSTORE";

/// A credential that can wrap and recover the store's [`DataKey`].
#[async_trait::async_trait]
pub trait KeySource: Send + Sync {
    fn kind(&self) -> &'static str;

    async fn wrap(&self, data_key: &DataKey) -> Result<StoredSlot, StoreError>;
    async fn unwrap(&self, slot: &StoredSlot) -> Result<DataKey, StoreError>;
}

/// Contains the metadata for the keystore header.
#[derive(Serialize, Deserialize)]
pub struct KeystoreHeader {
    pub magic: [u8; 8],
    pub version: u8,
    pub slots: Vec<StoredSlot>,
}

/// A persisted slot that wraps the store's [`DataKey`].
///
/// `kind` identifies the type of [`KeySource`] that can unwrap this slot.
#[derive(Serialize, Deserialize)]
pub struct StoredSlot {
    pub kind: String,
    pub params: Vec<u8>,
    pub wrapped: Vec<u8>,
}

/// TODO: Consider creating `KeyStoreError(Box<dyn Error>)` once more keystore impls are added
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum KeystoreError {
    #[error("incorrect password")]
    InvalidPassword,
    #[error("password must not be empty")]
    EmptyPassword,
    #[error("header declares key-derivation parameters this build does not accept")]
    UnsupportedParameters,
    #[error("no slot of kind {0} in this store")]
    NoMatchingSlot(&'static str),
}

impl KeystoreHeader {
    pub fn decode(bytes: Option<&[u8]>) -> Result<Self, StoreError> {
        let Some(bytes) = bytes else {
            return Err(StoreError::NotInitialized);
        };
        let header: Self = postcard::from_bytes(bytes)?;

        if header.magic != *HEADER_MAGIC {
            return Err(StoreError::Corrupt);
        }
        if header.version != STORE_VERSION {
            return Err(StoreError::UnsupportedVersion(header.version));
        }
        Ok(header)
    }

    pub fn encode(&self) -> Result<Vec<u8>, StoreError> {
        Ok(postcard::to_stdvec(self)?)
    }
}
