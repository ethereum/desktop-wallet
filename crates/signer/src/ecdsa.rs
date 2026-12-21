use alloy_consensus::SignableTransaction;
use alloy_dyn_abi::TypedData;
use alloy_eips::eip7702::Authorization;
use alloy_network::TxSigner;
use alloy_primitives::{Address, B256, Signature, eip191_hash_message};

use crate::SignerError;

/// Ethereum signer.
///
/// Implementations may not implement all signing methods, in which case they will
/// return `SignerError::Unsupported`.
#[async_trait::async_trait]
pub trait EcdsaSigner: Send + Sync {
    /// The signer's Ethereum address.
    fn address(&self) -> Address;

    /// Signs the given hash.
    async fn sign_hash(&self, hash: &B256) -> Result<Signature, SignerError>;

    /// Signs a message per [EIP-191].
    ///
    /// [EIP-191]: https://eips.ethereum.org/EIPS/eip-191
    async fn personal_sign(&self, message: &[u8]) -> Result<Signature, SignerError> {
        self.sign_hash(&eip191_hash_message(message)).await
    }

    /// Signs structured data per [EIP-712].
    ///
    /// [EIP-712]: https://eips.ethereum.org/EIPS/eip-712
    async fn sign_typed_data(&self, data: &TypedData) -> Result<Signature, SignerError> {
        self.sign_hash(&data.eip712_signing_hash().map_err(SignerError::other)?)
            .await
    }

    /// Signs a transaction per its signature hash.
    async fn sign_transaction(
        &self,
        tx: &mut dyn SignableTransaction<Signature>,
    ) -> Result<Signature, SignerError> {
        self.sign_hash(&tx.signature_hash()).await
    }

    /// Signs an [EIP-7702] authorization, delegating the signer's address to the implementation
    /// contract it names.
    ///
    /// [EIP-7702]: https://eips.ethereum.org/EIPS/eip-7702
    async fn sign_authorization(
        &self,
        authorization: &Authorization,
    ) -> Result<Signature, SignerError> {
        self.sign_hash(&authorization.signature_hash()).await
    }
}

/// Lets an `Arc<dyn EcdsaSigner>` sign for an alloy `EthereumWallet`.
#[async_trait::async_trait]
impl TxSigner<Signature> for dyn EcdsaSigner {
    fn address(&self) -> Address {
        EcdsaSigner::address(self)
    }

    async fn sign_transaction(
        &self,
        tx: &mut dyn SignableTransaction<Signature>,
    ) -> alloy_signer::Result<Signature> {
        EcdsaSigner::sign_transaction(self, tx)
            .await
            .map_err(alloy_signer::Error::other)
    }
}
