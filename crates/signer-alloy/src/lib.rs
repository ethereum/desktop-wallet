//! Alloy-backed signer implementation

use alloy_dyn_abi::TypedData;
use alloy_primitives::{Address, B256, Signature};
use alloy_signer::Signer;
use edw_signer::{EcdsaSigner, SignerError};

pub struct AlloySigner<S: Signer + Send + Sync> {
    inner: S,
}

impl<S: Signer + Send + Sync> AlloySigner<S> {
    pub fn new(inner: S) -> Self {
        Self { inner }
    }
}

#[async_trait::async_trait]
impl<S: Signer + Send + Sync> EcdsaSigner for AlloySigner<S> {
    fn address(&self) -> Address {
        self.inner.address()
    }

    async fn sign_hash(&self, hash: &B256) -> Result<Signature, SignerError> {
        self.inner
            .sign_hash(hash)
            .await
            .map_err(alloy_error_to_signer_error)
    }

    async fn personal_sign(&self, message: &[u8]) -> Result<Signature, SignerError> {
        self.inner
            .sign_message(message)
            .await
            .map_err(alloy_error_to_signer_error)
    }

    async fn sign_typed_data(&self, data: &TypedData) -> Result<Signature, SignerError> {
        self.inner
            .sign_dynamic_typed_data(&data)
            .await
            .map_err(alloy_error_to_signer_error)
    }
}

fn alloy_error_to_signer_error(err: alloy_signer::Error) -> SignerError {
    match err {
        alloy_signer::Error::UnsupportedOperation(_) => SignerError::Unsupported,
        _ => SignerError::other(err),
    }
}
