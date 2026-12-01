use alloy_primitives::{Address, B256, ChainId, Signature};
use alloy_signer::Signer as AlloySigner;
use alloy_signer_local::PrivateKeySigner;
use alloy_sol_types::{Eip712Domain, SolStruct};
use kohaku_tornadocash::Pool;
use kohaku_tornadocash_keychain::{Keychain, KeychainError};

use crate::signer::ledger::LedgerNoteSigner;

/// The pool the check derives a note in. Any pool works, since determinism does not depend on
/// the message signed.
const CHECK_POOL: Pool = Pool::ETHEREUM_ETHER_01;

/// A profile's Tornado note key, derived from its recovery phrase or held on its device.
pub enum NoteSigner {
    Phrase(PrivateKeySigner),
    Ledger(LedgerNoteSigner),
}

/// Why a signer failed [`check_deterministic`].
#[derive(Debug, thiserror::Error)]
pub enum NoteCheckError {
    #[error(
        "the signer gave two different signatures for the same note, so its Tornado notes could \
         not be recovered"
    )]
    NotDeterministic,
    #[error(transparent)]
    Keychain(#[from] KeychainError),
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

/// Fails unless `signer` derives the same note twice, which recovering its notes depends on.
///
/// Asks `signer` for two note signatures. The derived note stays in memory.
///
/// # Errors
/// [`NoteCheckError::NotDeterministic`] if the two notes differ, and
/// [`NoteCheckError::Keychain`] if a signature fails or is declined.
pub async fn check_deterministic<S: AlloySigner + Send + Sync>(
    signer: S,
) -> Result<(), NoteCheckError> {
    let keychain = Keychain::new(signer);
    let first = keychain.note(0, &CHECK_POOL).await?.note.commitment();
    let second = keychain.note(0, &CHECK_POOL).await?.note.commitment();
    if first != second {
        return Err(NoteCheckError::NotDeterministic);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    /// Signs with `first` once, then with `then`.
    struct ChangesKey {
        first: PrivateKeySigner,
        then: PrivateKeySigner,
        signed: AtomicBool,
    }

    #[async_trait::async_trait]
    impl AlloySigner for ChangesKey {
        async fn sign_hash(&self, hash: &B256) -> alloy_signer::Result<Signature> {
            if self.signed.swap(true, Ordering::SeqCst) {
                self.then.sign_hash(hash).await
            } else {
                self.first.sign_hash(hash).await
            }
        }

        fn address(&self) -> Address {
            self.first.address()
        }

        fn chain_id(&self) -> Option<ChainId> {
            None
        }

        fn set_chain_id(&mut self, _chain_id: Option<ChainId>) {}
    }

    fn key(byte: u8) -> PrivateKeySigner {
        PrivateKeySigner::from_slice(&[byte; 32]).unwrap()
    }

    #[tokio::test]
    async fn a_deterministic_signer_passes() {
        check_deterministic(key(1)).await.unwrap();
    }

    #[tokio::test]
    async fn a_signer_whose_second_note_differs_fails() {
        let signer = ChangesKey {
            first: key(1),
            then: key(2),
            signed: AtomicBool::new(false),
        };

        let error = check_deterministic(signer).await.unwrap_err();

        assert!(matches!(error, NoteCheckError::NotDeterministic));
    }
}
