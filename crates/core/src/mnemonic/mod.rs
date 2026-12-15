use std::{fmt, str::FromStr};

use alloy_primitives::Address;
use alloy_signer::k256::ecdsa::SigningKey;
use alloy_signer_local::PrivateKeySigner;
use bip32::{DerivationPath, XPrv};
use kohaku_stealth::scheme3::{Account, MetaAddress, StealthSchemeError};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::mnemonic::db::MnemonicDatabaseError;

pub mod db;
pub mod scan;

const ENGLISH_12: usize = 12;
const ENGLISH_24: usize = 24;

/// A BIP39 English mnemonic (12 or 24 words).
pub struct Mnemonic {
    inner: bip39::Mnemonic,
}

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct MnemonicRecord {
    pub index: u32,
    pub phrase: String,
}

#[derive(Debug, thiserror::Error)]
pub enum MnemonicError {
    #[error("mnemonic must be 12 or 24 English words")]
    WordCount,
    #[error("invalid mnemonic: {0}")]
    Phrase(#[from] bip39::Error),
    #[error("invalid derivation path: {0}")]
    Path(bip32::Error),
    #[error("key derivation failed: {0}")]
    Derivation(bip32::Error),
    #[error("derived key is not a valid secp256k1 scalar")]
    SigningKey,
    #[error("too many mnemonics")]
    TooMany,
    #[error("no mnemonic {0}")]
    Unresolved(u32),
    #[error("this recovery phrase is already stored")]
    DuplicatePhrase { index: u32 },
    #[error("this signer is already stored")]
    DuplicateSigner { index: u32 },
    #[error("this seed is already stored, as a Ledger or a recovery phrase")]
    DuplicateSeed { index: u32 },
    #[error("keyring entry {0} is an external signer, not a recovery phrase")]
    NotAPhrase(u32),
    #[error("EOA scan exceeded {0} addresses without an unused gap")]
    ScanLimit(u32),
    #[error(transparent)]
    Database(#[from] MnemonicDatabaseError),
    #[error(transparent)]
    ExternalSignerDatabase(#[from] crate::external_signer::db::ExternalSignerDatabaseError),
    #[error("network error: {0}")]
    Network(#[from] crate::network::endpoint::NetworkEndpointError),
    #[error("stealth scheme error: {0}")]
    StealthScheme(#[from] StealthSchemeError),
}

impl Mnemonic {
    /// Generates a new English mnemonic. 12 words, or 24 when `long_phrase` is set.
    pub fn generate(long_phrase: bool) -> Result<Self, MnemonicError> {
        let words = if long_phrase { ENGLISH_24 } else { ENGLISH_12 };
        let inner = bip39::Mnemonic::generate_in(bip39::Language::English, words)?;
        Ok(Self { inner })
    }

    /// Parses an English 12- or 24-word phrase.
    pub fn parse(phrase: &str) -> Result<Self, MnemonicError> {
        let cleaned = phrase.split_whitespace().collect::<Vec<_>>().join(" ");
        let inner = bip39::Mnemonic::parse_in_normalized(bip39::Language::English, &cleaned)?;
        let words = inner.word_count();
        if words != ENGLISH_12 && words != ENGLISH_24 {
            return Err(MnemonicError::WordCount);
        }
        Ok(Self { inner })
    }

    #[must_use]
    pub fn phrase(&self) -> Zeroizing<String> {
        Zeroizing::new(self.inner.to_string())
    }

    /// Tornado note keychain signer at `m/29795'/1'/<profileIndex>'`.
    /// This matches kohaku-cli's signature-derived Tornado notes.
    ///
    /// This is one secp256k1 key. The vault derives every note from its signatures.
    pub fn keychain_key(&self, profile_index: u32) -> Result<SigningKey, MnemonicError> {
        self.derive(&note_path(profile_index))
    }

    /// Standard public-address key at `m/44'/60'/<profileIndex>'/0/<address_index>`.
    ///
    /// `profile_index` defaults to `0` when omitted (`None`).
    pub fn standard_address_key(
        &self,
        address_index: u32,
        profile_index: impl Into<Option<u32>>,
    ) -> Result<SigningKey, MnemonicError> {
        let profile_index = profile_index.into().unwrap_or(0);
        self.derive(&format!(
            "m/44'/{coin}'/{profile_index}'/0/{address_index}",
            coin = 60
        ))
    }

    /// Standard public address at `m/44'/60'/<profileIndex>'/0/<address_index>`.
    ///
    /// `profile_index` defaults to `0` when omitted (`None`).
    pub fn standard_address(
        &self,
        address_index: u32,
        profile_index: impl Into<Option<u32>>,
    ) -> Result<Address, MnemonicError> {
        let key = self.standard_address_key(address_index, profile_index)?;
        Ok(PrivateKeySigner::from_signing_key(key).address())
    }

    /// Stealth spending key at `m/44'/60'/<profileIndex>'/5564'/1'/0`.
    ///
    /// `profile_index` defaults to `0` when omitted (`None`).
    pub fn stealth_spending_key(
        &self,
        profile_index: impl Into<Option<u32>>,
    ) -> Result<SigningKey, MnemonicError> {
        self.stealth_key(profile_index, 0)
    }

    /// Stealth viewing key at `m/44'/60'/<profileIndex>'/5564'/1'/1`.
    ///
    /// `profile_index` defaults to `0` when omitted (`None`).
    pub fn stealth_viewing_key(
        &self,
        profile_index: impl Into<Option<u32>>,
    ) -> Result<SigningKey, MnemonicError> {
        self.stealth_key(profile_index, 1)
    }

    fn stealth_key(
        &self,
        profile_index: impl Into<Option<u32>>,
        role: u32,
    ) -> Result<SigningKey, MnemonicError> {
        let profile_index = profile_index.into().unwrap_or(0);
        self.derive(&format!(
            "m/44'/{coin}'/{profile_index}'/5564'/1'/{role}",
            coin = 60
        ))
    }

    /// Stealth scheme 3 secret at `m/44'/60'/<profileIndex>'/5564'/3'/0'`.
    ///
    /// `profile_index` defaults to `0` when omitted (`None`).
    pub fn stealth_secret_scheme_3(
        &self,
        profile_index: impl Into<Option<u32>>,
    ) -> Result<Zeroizing<[u8; 32]>, MnemonicError> {
        let profile_index = profile_index.into().unwrap_or(0);
        let key = self.derive(&format!(
            "m/44'/{coin}'/{profile_index}'/5564'/3'/0'",
            coin = 60
        ))?;
        Ok(Zeroizing::new(key.to_bytes().into()))
    }

    /// Stealth scheme 3 meta address from the secret at `m/44'/60'/<profileIndex>'/5564'/3'/0'`.
    pub fn stealth_meta_address_scheme_3(
        &self,
        profile_index: u32,
    ) -> Result<MetaAddress, MnemonicError> {
        let secret = self.stealth_secret_scheme_3(profile_index)?;
        let account = Account::from_secret(&secret)?;
        Ok(account.meta_address().clone())
    }

    fn derive(&self, path: &str) -> Result<SigningKey, MnemonicError> {
        let seed = self.inner.to_seed("");
        let path = DerivationPath::from_str(path).map_err(MnemonicError::Path)?;
        let xprv = XPrv::derive_from_path(seed, &path).map_err(MnemonicError::Derivation)?;
        SigningKey::from_slice(&xprv.to_bytes()).map_err(|_| MnemonicError::SigningKey)
    }
}

impl MnemonicRecord {
    pub fn mnemonic(&self) -> Result<Mnemonic, MnemonicError> {
        Mnemonic::parse(&self.phrase)
    }
}

impl fmt::Debug for Mnemonic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mnemonic").field("phrase", &"***").finish()
    }
}

impl fmt::Debug for MnemonicRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MnemonicRecord")
            .field("index", &self.index)
            .field("phrase", &"***")
            .finish()
    }
}

/// The Tornado note key path of `profile_index`, shared by phrase and hardware wallet profiles.
pub(crate) fn note_path(profile_index: u32) -> String {
    format!("m/29795'/1'/{profile_index}'")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use alloy_primitives::hex;
    use kohaku_stealth::scheme3::{SchemeId3, StealthScheme};

    use super::*;

    const FIXTURE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    const FIRST_INDEX_OUTSIDE_BIP32_RANGE: u32 = 1 << 31;

    fn fixture() -> Mnemonic {
        Mnemonic::parse(FIXTURE).unwrap()
    }

    fn key_bytes(key: &SigningKey) -> [u8; 32] {
        key.to_bytes().into()
    }

    #[test]
    fn generate_is_12_or_24_english_words() {
        let short = Mnemonic::generate(false).unwrap().phrase();
        assert_eq!(short.split_whitespace().count(), 12);
        Mnemonic::parse(&short).unwrap();

        let long = Mnemonic::generate(true).unwrap().phrase();
        assert_eq!(long.split_whitespace().count(), 24);
        Mnemonic::parse(&long).unwrap();
    }

    #[test]
    fn parse_rejects_wrong_word_count_and_bad_checksum() {
        let fifteen = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        assert!(matches!(
            Mnemonic::parse(fifteen),
            Err(MnemonicError::WordCount | MnemonicError::Phrase(_))
        ));

        let bad = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon";
        assert!(Mnemonic::parse(bad).is_err());
    }

    #[test]
    fn derivation_is_deterministic_and_path_distinct() {
        let mnemonic = fixture();

        let std_0 = key_bytes(&mnemonic.standard_address_key(0, None).unwrap());
        let std_0_explicit = key_bytes(&mnemonic.standard_address_key(0, Some(0)).unwrap());
        assert_eq!(std_0, std_0_explicit);

        let std_1 = key_bytes(&mnemonic.standard_address_key(1, None).unwrap());
        let profile_1 = key_bytes(&mnemonic.standard_address_key(0, Some(1)).unwrap());
        let spend = key_bytes(&mnemonic.stealth_spending_key(None).unwrap());
        let view = key_bytes(&mnemonic.stealth_viewing_key(None).unwrap());
        let spend_1 = key_bytes(&mnemonic.stealth_spending_key(Some(1)).unwrap());
        let view_1 = key_bytes(&mnemonic.stealth_viewing_key(Some(1)).unwrap());

        let keys = [std_0, std_1, profile_1, spend, view, spend_1, view_1];
        for (i, a) in keys.iter().enumerate() {
            for b in keys.iter().skip(i + 1) {
                assert_ne!(a, b);
            }
        }

        let again = fixture();
        assert_eq!(
            std_0,
            key_bytes(&again.standard_address_key(0, None).unwrap())
        );
        assert_eq!(spend, key_bytes(&again.stealth_spending_key(None).unwrap()));
        assert_eq!(view, key_bytes(&again.stealth_viewing_key(None).unwrap()));

        // Known-answer: BIP39 `abandon…about` at m/44'/60'/0'/0/0.
        let expected = alloy_primitives::hex::decode_to_array::<_, 32>(
            "1ab42cc412b618bdea3a599e3c9bae199ebf030895b039e9db1e30dafb12b727",
        )
        .unwrap();
        assert_eq!(std_0, expected);
    }

    #[test]
    fn tornado_key_matches_kohaku_cli_keystore() {
        // derive-railgun-keys Mnemonic.to0xPrivateKey(FIXTURE, "m/29795'/1'/0'")
        let expected = alloy_primitives::hex::decode_to_array::<_, 32>(
            "5a0b790023fb11a062d90e7dc5b9164a4829271e006977b93d2618f744604993",
        )
        .unwrap();
        assert_eq!(key_bytes(&fixture().keychain_key(0).unwrap()), expected);
        assert_ne!(key_bytes(&fixture().keychain_key(1).unwrap()), expected);
    }

    #[test]
    fn stealth_secret_scheme_3_matches_cast_derivation() {
        // cast wallet private-key "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about" "m/44'/60'/0'/5564'/3'/0'"
        let expected_secret = hex::decode_to_array::<_, 32>(
            "025435e94347f151d7157011238f3c310023b4bc6698464cf84edbf8936923af",
        )
        .unwrap();

        let secret = fixture().stealth_secret_scheme_3(0).unwrap();

        assert_eq!(*secret, expected_secret);
    }

    #[test]
    fn stealth_secret_scheme_3_defaults_to_profile_0() {
        let mnemonic = fixture();

        let default_secret = mnemonic.stealth_secret_scheme_3(None).unwrap();
        let profile_0_secret = mnemonic.stealth_secret_scheme_3(0).unwrap();

        assert_eq!(*default_secret, *profile_0_secret);
    }

    #[test]
    fn stealth_secret_scheme_3_differs_between_profiles() {
        let mnemonic = fixture();

        let profile_0_secret = mnemonic.stealth_secret_scheme_3(0).unwrap();
        let profile_1_secret = mnemonic.stealth_secret_scheme_3(1).unwrap();

        assert_ne!(*profile_0_secret, *profile_1_secret);
    }

    #[test]
    fn stealth_secret_scheme_3_returns_error_for_index_outside_bip32_range() {
        let mnemonic = fixture();

        let stealth_secret_result =
            mnemonic.stealth_secret_scheme_3(FIRST_INDEX_OUTSIDE_BIP32_RANGE);

        assert!(matches!(stealth_secret_result, Err(MnemonicError::Path(_))));
    }

    #[test]
    fn stealth_meta_address_scheme_3_comes_from_the_profile_secret() {
        let mnemonic = fixture();
        let profile_1_secret = mnemonic.stealth_secret_scheme_3(1).unwrap();
        let expected_account = Account::from_secret(&profile_1_secret).unwrap();

        let meta_address = mnemonic.stealth_meta_address_scheme_3(1).unwrap();

        assert_eq!(
            SchemeId3::meta_to_bytes(&meta_address),
            SchemeId3::meta_to_bytes(expected_account.meta_address())
        );
    }

    #[test]
    fn stealth_meta_address_scheme_3_returns_error_for_index_outside_bip32_range() {
        let mnemonic = fixture();

        let meta_address_result =
            mnemonic.stealth_meta_address_scheme_3(FIRST_INDEX_OUTSIDE_BIP32_RANGE);

        assert!(matches!(meta_address_result, Err(MnemonicError::Path(_))));
    }

    #[tokio::test]
    async fn tornado_note_matches_kohaku_cli_signature_secrets() {
        use kohaku_tornadocash::Pool;
        use kohaku_tornadocash_keychain::Keychain;

        // @kohaku-eth/tornado-cash SignatureSecretManager, accountIndex 0,
        // FIXTURE, nonce 0, Ethereum 1 ETH pool.
        let signer = PrivateKeySigner::from_signing_key(fixture().keychain_key(0).unwrap());
        let hashes = Keychain::new(signer)
            .note_hashes(0, &[Pool::ETHEREUM_ETHER_1])
            .await
            .unwrap();
        assert_eq!(
            hashes[0].commitment.to_string(),
            "0x099917504687de2fdf1ad0ab34b8ba7b8fb1e944922dcbb9db4e3f84f8b165ea"
        );
        assert_eq!(
            hashes[0].nullifier_hash.to_string(),
            "0x02b7ec937ae334f5881b8c264dd6b887e7bc526c79c7365e067fc2ab9737c3b6"
        );
    }
}
