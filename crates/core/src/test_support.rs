use std::path::{Path, PathBuf};

use bip32::{DerivationPath, XPrv};
use edw_signer::SignerSource;
use edw_signer_protocol::{Pairing, ProfileKey};

use crate::{keyring::RegisteredSigner, mnemonic::Mnemonic};

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        Self(std::env::temp_dir().join(format!("edw-test-{}", uuid::Uuid::new_v4())))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn external_signer(phrase: &str, profile_index: u32) -> RegisteredSigner {
    let seed = bip39::Mnemonic::parse(phrase).unwrap().to_seed("");
    let path: DerivationPath = format!("m/44'/60'/{profile_index}'").parse().unwrap();
    let xpub = XPrv::derive_from_path(seed, &path).unwrap().public_key();
    let seed_identity = Mnemonic::parse(phrase)
        .unwrap()
        .standard_address(0, 0)
        .unwrap();
    let key = ProfileKey::new(profile_index, xpub).unwrap();
    RegisteredSigner::Edw(Pairing::new(seed_identity, vec![key]).unwrap().into())
}
