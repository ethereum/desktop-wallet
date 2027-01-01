use std::collections::BTreeSet;

use alloy_primitives::Address;
use bip32::{ChildNumber, ExtendedKey, Prefix, XPub};
use serde::{Deserialize, Serialize, Serializer};

const ACCOUNT_DEPTH: u8 = 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingRequest {
    pub profiles: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "PairingWire")]
pub struct Pairing {
    seed_identity: Address,
    profiles: Vec<ProfileKey>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ProfileKeyWire")]
pub struct ProfileKey {
    index: u32,
    #[serde(serialize_with = "serialize_xpub")]
    xpub: XPub,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PairingWire {
    seed_identity: Address,
    profiles: Vec<ProfileKey>,
}

#[derive(Deserialize)]
struct ProfileKeyWire {
    index: u32,
    xpub: String,
}

#[derive(Debug, thiserror::Error)]
pub enum PairingError {
    #[error("duplicate profile index {0}")]
    DuplicateProfile(u32),
    #[error("the account key is not an `xpub`")]
    NotXpub,
    #[error("the account key is not at m/44'/60'/{index}'")]
    WrongPath { index: u32 },
    #[error("profile 0 key derives {derived}, not seed identity {expected}")]
    SeedIdentityMismatch { expected: Address, derived: Address },
    #[error("invalid account key: {0}")]
    Key(#[from] bip32::Error),
}

impl Pairing {
    /// Checks `seed_identity` only against a profile 0 key; without one it is unverified.
    pub fn new(seed_identity: Address, profiles: Vec<ProfileKey>) -> Result<Self, PairingError> {
        let mut seen = BTreeSet::new();
        for key in &profiles {
            if !seen.insert(key.index) {
                return Err(PairingError::DuplicateProfile(key.index));
            }
            if key.index == 0 {
                let derived = key.standard_address(0)?;
                if derived != seed_identity {
                    return Err(PairingError::SeedIdentityMismatch {
                        expected: seed_identity,
                        derived,
                    });
                }
            }
        }
        Ok(Self {
            seed_identity,
            profiles,
        })
    }

    /// The address at `m/44'/60'/0'/0/0`, for the user to compare on both screens.
    #[must_use]
    pub const fn seed_identity(&self) -> Address {
        self.seed_identity
    }

    #[must_use]
    pub fn profiles(&self) -> &[ProfileKey] {
        &self.profiles
    }
}

impl TryFrom<PairingWire> for Pairing {
    type Error = PairingError;

    fn try_from(wire: PairingWire) -> Result<Self, Self::Error> {
        Self::new(wire.seed_identity, wire.profiles)
    }
}

impl ProfileKey {
    pub fn new(index: u32, xpub: XPub) -> Result<Self, PairingError> {
        let child = ChildNumber::new(index, true).map_err(|_| PairingError::WrongPath { index })?;
        if xpub.attrs().depth != ACCOUNT_DEPTH || xpub.attrs().child_number != child {
            return Err(PairingError::WrongPath { index });
        }
        Ok(Self { index, xpub })
    }

    #[must_use]
    pub const fn index(&self) -> u32 {
        self.index
    }

    /// The address at `m/44'/60'/<index>'/0/<address_index>`.
    pub fn standard_address(&self, address_index: u32) -> Result<Address, PairingError> {
        let external = self.xpub.derive_child(ChildNumber::new(0, false)?)?;
        let key = external.derive_child(ChildNumber::new(address_index, false)?)?;
        Ok(Address::from_public_key(key.public_key()))
    }
}

impl TryFrom<ProfileKeyWire> for ProfileKey {
    type Error = PairingError;

    fn try_from(wire: ProfileKeyWire) -> Result<Self, Self::Error> {
        let key = wire.xpub.parse::<ExtendedKey>()?;
        if key.prefix != Prefix::XPUB {
            return Err(PairingError::NotXpub);
        }
        Self::new(wire.index, XPub::try_from(key)?)
    }
}

fn serialize_xpub<S: Serializer>(xpub: &XPub, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&xpub.to_string(Prefix::XPUB))
}
