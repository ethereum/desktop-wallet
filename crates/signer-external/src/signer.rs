use std::sync::Arc;

use alloy_consensus::SignableTransaction;
use alloy_eips::eip7702::Authorization;
use alloy_primitives::{Address, B256, Signature};
use edw_signer::{EcdsaSigner, SignerError};
use edw_signer_protocol::{EcdsaSignature, Method};

use crate::{ExternalSignerError, Transport, client::request};

pub struct ExternalSigner {
    address: Address,
    transport: Arc<dyn Transport>,
}

impl ExternalSigner {
    #[must_use]
    pub fn new(address: Address, transport: Arc<dyn Transport>) -> Self {
        Self { address, transport }
    }

    async fn sign(&self, method: Method, hash: &B256) -> Result<Signature, ExternalSignerError> {
        let signature: EcdsaSignature = request(method, self.transport.as_ref()).await?;
        let signature = Signature::from(signature);
        match signature.recover_address_from_prehash(hash) {
            // Recovery accepts a high `s`, which Ethereum refuses (EIP-2, EIP-7702).
            Ok(address) if address == self.address => Ok(signature.normalized_s()),
            _ => Err(ExternalSignerError::WrongSignature {
                expected: self.address,
            }),
        }
    }
}

#[async_trait::async_trait]
impl EcdsaSigner for ExternalSigner {
    fn address(&self) -> Address {
        self.address
    }

    async fn sign_hash(&self, _hash: &B256) -> Result<Signature, SignerError> {
        // The external signer cannot show the user what a bare hash signs.
        Err(SignerError::Unsupported)
    }

    async fn sign_transaction(
        &self,
        tx: &mut dyn SignableTransaction<Signature>,
    ) -> Result<Signature, SignerError> {
        let method = Method::SignTransaction {
            address: self.address,
            transaction: tx.encoded_for_signing().into(),
        };
        let hash = tx.signature_hash();
        Ok(self.sign(method, &hash).await?)
    }

    async fn sign_authorization(
        &self,
        authorization: &Authorization,
    ) -> Result<Signature, SignerError> {
        let method = Method::SignAuthorization {
            address: self.address,
            authorization: authorization.clone(),
        };
        Ok(self.sign(method, &authorization.signature_hash()).await?)
    }
}
