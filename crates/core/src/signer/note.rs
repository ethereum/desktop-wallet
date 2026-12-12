use alloy_dyn_abi::TypedData;
use alloy_primitives::{Address, B256, ChainId, Signature};
use alloy_signer::Signer as AlloySigner;
use alloy_signer_local::PrivateKeySigner;
use alloy_sol_types::{Eip712Domain, SolStruct};

use crate::signer::ledger::LedgerNoteSigner;

/// A profile's Tornado note key, derived from its recovery phrase or held on its device.
pub enum NoteSigner {
    Phrase(PrivateKeySigner),
    Ledger(LedgerNoteSigner),
}

#[async_trait::async_trait]
impl AlloySigner for NoteSigner {
    async fn sign_hash(&self, hash: &B256) -> alloy_signer::Result<Signature> {
        match self {
            Self::Phrase(signer) => signer.sign_hash(hash).await,
            Self::Ledger(signer) => signer.sign_hash(hash).await,
        }
    }

    async fn sign_typed_data<T: SolStruct + Send + Sync>(
        &self,
        payload: &T,
        domain: &Eip712Domain,
    ) -> alloy_signer::Result<Signature> {
        match self {
            Self::Phrase(signer) => signer.sign_typed_data(payload, domain).await,
            Self::Ledger(signer) => signer.sign_typed_data(payload, domain).await,
        }
    }

    async fn sign_dynamic_typed_data(
        &self,
        payload: &TypedData,
    ) -> alloy_signer::Result<Signature> {
        match self {
            Self::Phrase(signer) => signer.sign_dynamic_typed_data(payload).await,
            Self::Ledger(signer) => signer.sign_dynamic_typed_data(payload).await,
        }
    }

    fn address(&self) -> Address {
        match self {
            Self::Phrase(signer) => signer.address(),
            Self::Ledger(signer) => signer.address(),
        }
    }

    fn chain_id(&self) -> Option<ChainId> {
        match self {
            Self::Phrase(signer) => signer.chain_id(),
            Self::Ledger(signer) => signer.chain_id(),
        }
    }

    fn set_chain_id(&mut self, chain_id: Option<ChainId>) {
        match self {
            Self::Phrase(signer) => signer.set_chain_id(chain_id),
            Self::Ledger(signer) => signer.set_chain_id(chain_id),
        }
    }
}
