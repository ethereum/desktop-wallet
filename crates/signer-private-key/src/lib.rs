use alloy_primitives::{Address, B256, Signature};
use alloy_signer::{SignerSync, k256::ecdsa::SigningKey};
use edw_signer::{EcdsaSigner, SignerError};

/// An [`EcdsaSigner`] backed by a local private key.
pub struct PrivateKeySigner {
    inner: alloy_signer_local::PrivateKeySigner,
}

impl PrivateKeySigner {
    #[must_use]
    pub fn from_signing_key(key: SigningKey) -> Self {
        Self {
            inner: alloy_signer_local::PrivateKeySigner::from_signing_key(key),
        }
    }
}

#[async_trait::async_trait]
impl EcdsaSigner for PrivateKeySigner {
    fn address(&self) -> Address {
        self.inner.address()
    }

    async fn sign_hash(&self, hash: &B256) -> Result<Signature, SignerError> {
        self.inner.sign_hash_sync(hash).map_err(SignerError::other)
    }
}
