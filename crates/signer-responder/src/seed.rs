use alloy_primitives::{Address, B256};
use alloy_signer::SignerSync;
use alloy_signer_local::PrivateKeySigner;
use bip32::{ChildNumber, XPrv};
use edw_signer_protocol::{EcdsaSignature, Pairing, ProfileKey};

use crate::RequestError;

pub const PROFILE: u32 = 0;

const ACCOUNT_PATH: &str = "m/44'/60'/0'";
/// The wallet's own limit on address indexes.
const MAX_INDEX: u32 = 1000;

pub fn seed_identity(seed: &[u8; 64]) -> Result<Address, RequestError> {
    Ok(pairing(seed)?.seed_identity())
}

pub fn pairing(seed: &[u8; 64]) -> Result<Pairing, RequestError> {
    let key = ProfileKey::new(PROFILE, account(seed)?.public_key())?;
    Ok(Pairing::new(key.standard_address(0)?, vec![key])?)
}

pub fn sign(
    seed: &[u8; 64],
    address: Address,
    hash: &B256,
) -> Result<Option<EcdsaSignature>, RequestError> {
    let addresses = account(seed)?.derive_child(ChildNumber::new(0, false)?)?;
    for index in 0..MAX_INDEX {
        let key = addresses.derive_child(ChildNumber::new(index, false)?)?;
        if Address::from_public_key(key.public_key().public_key()) == address {
            let signer = PrivateKeySigner::from_signing_key(key.private_key().clone());
            return Ok(Some(signer.sign_hash_sync(hash)?.into()));
        }
    }
    Ok(None)
}

fn account(seed: &[u8; 64]) -> Result<XPrv, RequestError> {
    Ok(XPrv::derive_from_path(seed, &ACCOUNT_PATH.parse()?)?)
}
