use alloy_consensus::SignableTransaction;
use alloy_dyn_abi::TypedData;
use alloy_eips::eip7702::Authorization;
use alloy_network::TxSignerSync;
use alloy_primitives::{Address, Signature};
use alloy_signer::{SignerSync, k256::ecdsa::SigningKey};
use alloy_signer_local::PrivateKeySigner;

use crate::signer::{Signer, SignerError};

pub const SIMPLE_SIGNER_TAG: &str = "simple-signer";

/// A [`Signer`] backed by a local private key.
pub struct SimpleSigner {
    signer: PrivateKeySigner,
}

#[derive(Debug, thiserror::Error)]
pub enum SimpleSignerError {
    #[error("signing error: {0}")]
    Signing(#[from] alloy_signer::Error),
    #[error("typed data error: {0}")]
    TypedData(#[from] alloy_dyn_abi::Error),
}

impl SimpleSigner {
    /// Creates a signer over `signing_key`.
    #[must_use]
    pub fn from_key(signing_key: SigningKey) -> Self {
        Self {
            signer: PrivateKeySigner::from_signing_key(signing_key),
        }
    }

    #[must_use]
    pub fn address(&self) -> Address {
        self.signer.address()
    }
}

#[async_trait::async_trait]
impl Signer for SimpleSigner {
    fn tag(&self) -> &'static str {
        SIMPLE_SIGNER_TAG
    }

    fn address(&self) -> Address {
        self.signer.address()
    }

    async fn personal_sign(&self, message: &[u8]) -> Result<Signature, SignerError> {
        let signature = self
            .signer
            .sign_message_sync(message)
            .map_err(SimpleSignerError::from)?;
        Ok(signature)
    }

    async fn sign_typed_data(&self, data: &TypedData) -> Result<Signature, SignerError> {
        let signature = self
            .signer
            .sign_dynamic_typed_data_sync(data)
            .map_err(SimpleSignerError::from)?;
        Ok(signature)
    }

    async fn sign_transaction(
        &self,
        tx: &mut dyn SignableTransaction<Signature>,
    ) -> Result<Signature, SignerError> {
        let signature = self
            .signer
            .sign_transaction_sync(tx)
            .map_err(SimpleSignerError::from)?;
        Ok(signature)
    }

    async fn sign_authorization(
        &self,
        authorization: &Authorization,
    ) -> Result<Signature, SignerError> {
        let signature = self
            .signer
            .sign_hash_sync(&authorization.signature_hash())
            .map_err(SimpleSignerError::from)?;
        Ok(signature)
    }
}

impl From<SimpleSignerError> for SignerError {
    fn from(err: SimpleSignerError) -> Self {
        SignerError::Other(Box::new(err))
    }
}
