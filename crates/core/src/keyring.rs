use serde::{Deserialize, Serialize};

use crate::{
    external_signer::{ExternalSigner, ExternalSignerRecord},
    mnemonic::{Mnemonic, MnemonicError, MnemonicRecord},
};

/// The secret material profiles derive from: recovery phrases and external signers.
///
/// Both share one index space.
#[derive(Default, Serialize, Deserialize)]
pub struct Keyring {
    mnemonics: Vec<MnemonicRecord>,
    external_signers: Vec<ExternalSignerRecord>,
}

impl Keyring {
    #[must_use]
    pub fn mnemonics(&self) -> &[MnemonicRecord] {
        &self.mnemonics
    }

    pub fn mnemonic(&self, index: u32) -> Result<&MnemonicRecord, MnemonicError> {
        if let Some(record) = self.mnemonics.iter().find(|record| record.index == index) {
            return Ok(record);
        }
        match self.external_signer(index) {
            Some(_) => Err(MnemonicError::NotAPhrase(index)),
            None => Err(MnemonicError::Unresolved(index)),
        }
    }

    #[must_use]
    pub fn external_signer(&self, index: u32) -> Option<&ExternalSignerRecord> {
        self.external_signers
            .iter()
            .find(|record| record.index == index)
    }

    /// The index the next stored phrase or signer will get.
    pub fn next_index(&self) -> Result<u32, MnemonicError> {
        let stored = self.mnemonics.len() + self.external_signers.len();
        u32::try_from(stored).map_err(|_| MnemonicError::TooMany)
    }

    /// Errors if `signer`'s seed is already stored, as a signer or as a recovery phrase.
    pub fn check_new_external_signer(&self, signer: &ExternalSigner) -> Result<(), MnemonicError> {
        if let Some(existing) = self
            .external_signers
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
        for record in &self.mnemonics {
            if record.mnemonic()?.standard_address(0, 0)?.address() == identity {
                return Err(MnemonicError::DuplicateSeed {
                    index: record.index,
                });
            }
        }
        Ok(())
    }

    /// Errors if `phrase`'s seed is already stored, as a phrase or as an external signer.
    pub fn check_new_mnemonic(&self, phrase: &str) -> Result<(), MnemonicError> {
        let mnemonic = Mnemonic::parse(phrase)?;
        let normalized = mnemonic.phrase();
        if let Some(existing) = self
            .mnemonics
            .iter()
            .find(|record| record.phrase == normalized.as_str())
        {
            return Err(MnemonicError::DuplicatePhrase {
                index: existing.index,
            });
        }
        let identity = mnemonic.standard_address(0, 0)?.address();
        if let Some(existing) = self
            .external_signers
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
    #[expect(unreachable_code, reason = "`ExternalSigner` has no variants yet")]
    pub fn add_external_signer(
        &mut self,
        signer: ExternalSigner,
    ) -> Result<ExternalSignerRecord, MnemonicError> {
        self.check_new_external_signer(&signer)?;
        let record = ExternalSignerRecord {
            index: self.next_index()?,
            signer,
        };
        self.external_signers.push(record.clone());
        Ok(record)
    }

    /// Stores `phrase`. Errors as [`Self::check_new_mnemonic`].
    pub fn add_mnemonic(&mut self, phrase: &str) -> Result<MnemonicRecord, MnemonicError> {
        let normalized = Mnemonic::parse(phrase)?.phrase();
        self.check_new_mnemonic(&normalized)?;
        let record = MnemonicRecord {
            index: self.next_index()?,
            phrase: normalized.to_string(),
        };
        self.mnemonics.push(record.clone());
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    #[test]
    fn a_stored_phrase_cannot_be_stored_again() {
        let mut keyring = Keyring::default();
        keyring.add_mnemonic(FIXTURE).unwrap();

        let error = keyring.add_mnemonic(FIXTURE).unwrap_err();

        assert!(matches!(error, MnemonicError::DuplicatePhrase { index: 0 }));
    }
}
