use std::sync::Arc;

use alloy_primitives::{Address, Bytes, Signature};

use super::SafeTx;
use crate::signer::{Signer, SignerError};

/// An owner of a Safe that can approve one Safe transaction.
#[async_trait::async_trait]
pub trait SafeOwner: Send + Sync {
    /// The address the Safe lists as this owner.
    fn owner(&self) -> Address;

    /// Approves `tx` on `safe` on chain `chain_id`, returning this owner's entry for
    /// `execTransaction`'s `signatures`.
    ///
    /// An implementation that prompts must show what `tx` does, not only its hash.
    ///
    /// # Errors
    /// [`SafeOwnerError::Rejected`] when the holder declined, [`SafeOwnerError::WrongDevice`]
    /// when the connected device holds another key, [`SafeOwnerError::Timeout`] when no answer
    /// came, and [`SafeOwnerError::Other`] otherwise.
    async fn sign_safe_tx(
        &self,
        tx: &SafeTx,
        safe: Address,
        chain_id: u64,
    ) -> Result<OwnerSignature, SafeOwnerError>;
}

/// One owner's approval in `execTransaction`'s `signatures`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnerSignature {
    /// An ECDSA signature by the owner's key over the Safe transaction hash.
    Ecdsa(Signature),
    /// Data the owner contract's EIP-1271 `isValidSignature` accepts for the hash.
    Contract(Bytes),
}

#[derive(Debug, thiserror::Error)]
pub enum SafeOwnerError {
    #[error("declined on the signer")]
    Rejected,
    #[error("the connected device is not this profile's")]
    WrongDevice,
    #[error("the signer did not answer in time")]
    Timeout,
    #[error(transparent)]
    Other(Box<dyn std::error::Error + Send + Sync>),
}

/// A [`Signer`] as a Safe owner, approving through EIP-712.
pub struct SignerOwner(pub Arc<dyn Signer>);

impl From<SignerError> for SafeOwnerError {
    fn from(error: SignerError) -> Self {
        match error {
            SignerError::Rejected => Self::Rejected,
            SignerError::Other(source) => Self::Other(source),
        }
    }
}

#[async_trait::async_trait]
impl SafeOwner for SignerOwner {
    fn owner(&self) -> Address {
        self.0.address()
    }

    async fn sign_safe_tx(
        &self,
        tx: &SafeTx,
        safe: Address,
        chain_id: u64,
    ) -> Result<OwnerSignature, SafeOwnerError> {
        let signature = self
            .0
            .sign_typed_data(&tx.typed_data(safe, chain_id))
            .await?;
        Ok(OwnerSignature::Ecdsa(signature))
    }
}
