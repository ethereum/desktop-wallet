use edw_signer::SignerSource;
use edw_signer_external::ExternalSignerSource;
use serde::{Deserialize, Serialize};

use crate::mnemonic::{Mnemonic, MnemonicError, MnemonicRecord};

/// Recovery phrases and external signers share one index space.
#[derive(Default, Serialize, Deserialize)]
pub struct Keyring {
    mnemonics: Vec<MnemonicRecord>,
    external_signers: Vec<ExternalSignerRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExternalSignerRecord {
    pub index: u32,
    pub signer: RegisteredSigner,
}

// Stored by position: append variants, and never reorder them or change their fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RegisteredSigner {
    Edw(ExternalSignerSource),
}

impl RegisteredSigner {
    fn source(&self) -> Box<dyn SignerSource> {
        match self {
            Self::Edw(source) => Box::new(source.clone()),
        }
    }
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

    pub fn signer_source(&self, index: u32) -> Result<Box<dyn SignerSource>, MnemonicError> {
        match self.external_signer(index) {
            Some(record) => Ok(record.signer.source()),
            None => Ok(Box::new(self.mnemonic(index)?.mnemonic()?)),
        }
    }

    /// The index the next stored phrase or signer will get.
    pub fn next_index(&self) -> Result<u32, MnemonicError> {
        let stored = self.mnemonics.len() + self.external_signers.len();
        u32::try_from(stored).map_err(|_| MnemonicError::TooMany)
    }

    /// Needs the key of profile 0, whose first address identifies the seed.
    pub fn add_external_signer(
        &mut self,
        signer: RegisteredSigner,
    ) -> Result<ExternalSignerRecord, MnemonicError> {
        self.check_new_seed(signer.source().as_ref())?;
        let record = ExternalSignerRecord {
            index: self.next_index()?,
            signer,
        };
        self.external_signers.push(record.clone());
        Ok(record)
    }

    pub fn add_mnemonic(&mut self, phrase: &str) -> Result<MnemonicRecord, MnemonicError> {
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
        self.check_new_seed(&mnemonic)?;
        let record = MnemonicRecord {
            index: self.next_index()?,
            phrase: normalized.to_string(),
        };
        self.mnemonics.push(record.clone());
        Ok(record)
    }

    fn check_new_seed(&self, source: &dyn SignerSource) -> Result<(), MnemonicError> {
        let identity = source.standard_address(0, 0)?;
        for index in 0..self.next_index()? {
            if self.signer_source(index)?.standard_address(0, 0)? == identity {
                return Err(MnemonicError::DuplicateSeed { index });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use alloy_primitives::hex;

    use super::*;
    use crate::test_support::external_signer;

    const FIXTURE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    #[test]
    fn a_stored_phrase_cannot_be_stored_again() {
        let mut keyring = Keyring::default();
        keyring.add_mnemonic(FIXTURE).unwrap();

        let error = keyring.add_mnemonic(FIXTURE).unwrap_err();

        assert!(matches!(error, MnemonicError::DuplicatePhrase { index: 0 }));
    }

    #[test]
    fn the_signer_of_a_stored_phrase_is_refused() {
        let mut keyring = Keyring::default();
        keyring.add_mnemonic(FIXTURE).unwrap();

        let error = keyring
            .add_external_signer(external_signer(FIXTURE, 0))
            .unwrap_err();

        assert!(matches!(error, MnemonicError::DuplicateSeed { index: 0 }));
    }

    #[test]
    fn the_phrase_of_a_stored_signer_is_refused() {
        let mut keyring = Keyring::default();
        keyring
            .add_external_signer(external_signer(FIXTURE, 0))
            .unwrap();

        let error = keyring.add_mnemonic(FIXTURE).unwrap_err();

        assert!(matches!(error, MnemonicError::DuplicateSeed { index: 0 }));
    }

    #[test]
    fn a_signer_without_the_key_of_profile_0_is_refused() {
        let mut keyring = Keyring::default();

        let error = keyring
            .add_external_signer(external_signer(FIXTURE, 1))
            .unwrap_err();

        assert!(matches!(error, MnemonicError::SignerSource(_)));
    }

    #[test]
    fn a_keyring_saved_with_an_external_signer_still_opens() {
        let saved = hex!(
            "00010000149858effd232b4033e47d90003d41ec34ecaeda9401006f787075623644436f43705375515a42326a6177716e474d455053363365504b576b77575048345455343551374c505857754e6438544d7456785272676a744573687571704b336d6468615748504673426e67683547465a614d36736933795a64557354386464594d3350776e415474"
        );

        let keyring: Keyring = postcard::from_bytes(&saved).unwrap();

        assert_eq!(
            keyring.external_signer(0).unwrap().signer,
            external_signer(FIXTURE, 0)
        );
    }
}
