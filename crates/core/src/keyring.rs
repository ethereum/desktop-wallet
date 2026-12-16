use std::sync::Arc;

use zeroize::Zeroizing;

use crate::{
    database::{Database, DatabaseGuard, scoped::ScopedDatabase},
    external_signer::{ExternalSigner, ExternalSignerRecord, db::ExternalSignerDb},
    mnemonic::{
        Mnemonic, MnemonicError, MnemonicRecord,
        db::{MnemonicDatabaseError, MnemonicDb},
    },
};

/// The secret material profiles derive from: recovery phrases and external signers.
///
/// Both share one index space.
pub struct Keyring {
    db: ScopedDatabase,
}

impl Keyring {
    pub fn new(store: Arc<dyn Database>) -> Self {
        Self {
            db: ScopedDatabase::new(store, b"mnemonics"),
        }
    }

    pub async fn mnemonics(&self) -> Result<Vec<MnemonicRecord>, MnemonicError> {
        Ok(self.db.get_mnemonics().await?)
    }

    pub async fn mnemonic(&self, index: u32) -> Result<MnemonicRecord, MnemonicError> {
        if let Some(record) = self
            .mnemonics()
            .await?
            .into_iter()
            .find(|record| record.index == index)
        {
            return Ok(record);
        }
        match self.external_signer(index).await? {
            Some(_) => Err(MnemonicError::NotAPhrase(index)),
            None => Err(MnemonicError::Unresolved(index)),
        }
    }

    pub async fn external_signer(
        &self,
        index: u32,
    ) -> Result<Option<ExternalSignerRecord>, MnemonicError> {
        Ok(self
            .db
            .get_external_signers()
            .await?
            .into_iter()
            .find(|record| record.index == index))
    }

    /// The index the next stored phrase or signer will get.
    pub async fn next_index(&self) -> Result<u32, MnemonicError> {
        let stored = self.mnemonics().await?.len() + self.db.get_external_signers().await?.len();
        u32::try_from(stored).map_err(|_| MnemonicError::TooMany)
    }

    /// Errors if `signer`'s seed is already stored, as a signer or as a recovery phrase.
    pub async fn check_new_external_signer(
        &self,
        signer: &ExternalSigner,
    ) -> Result<(), MnemonicError> {
        if let Some(existing) = self
            .db
            .get_external_signers()
            .await?
            .iter()
            .find(|record| record.signer == *signer)
        {
            return Err(MnemonicError::DuplicateSigner {
                index: existing.index,
            });
        }
        let Some(identity) = signer.seed_identity() else {
            return Ok(());
        };
        for record in self.mnemonics().await? {
            if record.mnemonic()?.standard_address(0, 0)? == identity {
                return Err(MnemonicError::DuplicateSeed {
                    index: record.index,
                });
            }
        }
        Ok(())
    }

    /// Errors if `phrase`'s seed is already stored, as a phrase or as an external signer.
    pub async fn check_new_mnemonic(&self, phrase: &str) -> Result<(), MnemonicError> {
        let mnemonic = Mnemonic::parse(phrase)?;
        let normalized = mnemonic.phrase();
        if let Some(existing) = self
            .mnemonics()
            .await?
            .iter()
            .find(|record| record.phrase == normalized.as_str())
        {
            return Err(MnemonicError::DuplicatePhrase {
                index: existing.index,
            });
        }
        let identity = mnemonic.standard_address(0, 0)?;
        if let Some(existing) = self
            .db
            .get_external_signers()
            .await?
            .iter()
            .find(|record| record.signer.seed_identity() == Some(identity))
        {
            return Err(MnemonicError::DuplicateSeed {
                index: existing.index,
            });
        }
        Ok(())
    }

    /// Stores `signer`. Errors as [`Self::check_new_external_signer`].
    pub async fn add_external_signer(
        &self,
        signer: ExternalSigner,
    ) -> Result<ExternalSignerRecord, MnemonicError> {
        let _guard = self.lock().await?;
        self.check_new_external_signer(&signer).await?;
        let mut records = self.db.get_external_signers().await?;
        let record = ExternalSignerRecord {
            index: self.next_index().await?,
            signer,
        };
        records.push(record.clone());
        self.db.put_external_signers(&records).await?;
        Ok(record)
    }

    /// Stores `phrase`. Errors as [`Self::check_new_mnemonic`].
    pub async fn add_mnemonic(
        &self,
        phrase: Zeroizing<String>,
    ) -> Result<MnemonicRecord, MnemonicError> {
        let normalized = Mnemonic::parse(&phrase)?.phrase();
        let _guard = self.lock().await?;
        self.check_new_mnemonic(&normalized).await?;
        let mut records = self.mnemonics().await?;
        let record = MnemonicRecord {
            index: self.next_index().await?,
            phrase: normalized.to_string(),
        };
        records.push(record.clone());
        self.db.put_mnemonics(&records).await?;
        Ok(record)
    }

    /// Phrases and signers are stored apart, so no single write keeps their shared index unique.
    async fn lock(&self) -> Result<DatabaseGuard, MnemonicError> {
        Ok(self.db.lock().await.map_err(MnemonicDatabaseError::from)?)
    }
}

#[cfg(test)]
mod tests {
    use alloy_primitives::Address;

    use super::*;
    use crate::database::memory::MemoryDatabase;

    const FIXTURE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    const LEDGER: ExternalSigner = ExternalSigner::Ledger {
        identity: Address::repeat_byte(1),
    };

    #[tokio::test]
    async fn a_stored_phrase_cannot_be_stored_again() {
        let keyring = Keyring::new(Arc::new(MemoryDatabase::new()));
        keyring
            .add_mnemonic(Zeroizing::new(FIXTURE.to_string()))
            .await
            .unwrap();

        let error = keyring
            .add_mnemonic(Zeroizing::new(FIXTURE.to_string()))
            .await
            .unwrap_err();

        assert!(matches!(error, MnemonicError::DuplicatePhrase { index: 0 }));
    }

    #[tokio::test]
    async fn a_stored_signer_cannot_be_stored_again() {
        let keyring = Keyring::new(Arc::new(MemoryDatabase::new()));
        keyring.add_external_signer(LEDGER).await.unwrap();

        let error = keyring.add_external_signer(LEDGER).await.unwrap_err();

        assert!(matches!(error, MnemonicError::DuplicateSigner { index: 0 }));
    }

    #[tokio::test]
    async fn a_ledger_of_a_stored_phrase_cannot_be_stored() {
        let keyring = Keyring::new(Arc::new(MemoryDatabase::new()));
        let identity = Mnemonic::parse(FIXTURE)
            .unwrap()
            .standard_address(0, 0)
            .unwrap();
        keyring
            .add_mnemonic(Zeroizing::new(FIXTURE.to_string()))
            .await
            .unwrap();

        let error = keyring
            .add_external_signer(ExternalSigner::Ledger { identity })
            .await
            .unwrap_err();

        assert!(matches!(error, MnemonicError::DuplicateSeed { index: 0 }));
    }

    #[tokio::test]
    async fn the_phrase_of_a_stored_ledger_cannot_be_stored() {
        let keyring = Keyring::new(Arc::new(MemoryDatabase::new()));
        let identity = Mnemonic::parse(FIXTURE)
            .unwrap()
            .standard_address(0, 0)
            .unwrap();
        keyring
            .add_external_signer(ExternalSigner::Ledger { identity })
            .await
            .unwrap();

        let error = keyring
            .add_mnemonic(Zeroizing::new(FIXTURE.to_string()))
            .await
            .unwrap_err();

        assert!(matches!(error, MnemonicError::DuplicateSeed { index: 0 }));
    }

    #[tokio::test]
    async fn a_phrase_stored_after_a_signer_takes_the_next_index() {
        let keyring = Keyring::new(Arc::new(MemoryDatabase::new()));
        keyring.add_external_signer(LEDGER).await.unwrap();

        let record = keyring
            .add_mnemonic(Zeroizing::new(FIXTURE.to_string()))
            .await
            .unwrap();

        assert_eq!(record.index, 1);
    }

    #[tokio::test]
    async fn a_signer_stored_after_a_phrase_takes_the_next_index() {
        let keyring = Keyring::new(Arc::new(MemoryDatabase::new()));
        keyring
            .add_mnemonic(Zeroizing::new(FIXTURE.to_string()))
            .await
            .unwrap();

        let record = keyring.add_external_signer(LEDGER).await.unwrap();

        assert_eq!(record.index, 1);
    }

    #[tokio::test]
    async fn a_signer_index_is_not_a_phrase() {
        let keyring = Keyring::new(Arc::new(MemoryDatabase::new()));
        keyring.add_external_signer(LEDGER).await.unwrap();

        let error = keyring.mnemonic(0).await.unwrap_err();

        assert!(matches!(error, MnemonicError::NotAPhrase(0)));
    }
}
