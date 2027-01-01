use alloy_primitives::Address;
use edw_signer::SignerSource;
use serde::{Deserialize, Serialize};

use crate::mnemonic::MnemonicError;

/// A profile's standard address and where it was derived.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedAddress {
    address: Address,
    index: u32,
}

impl DerivedAddress {
    /// Does not check that `address` was derived at `index`.
    #[must_use]
    pub(crate) const fn new(address: Address, index: u32) -> Self {
        Self { address, index }
    }

    pub fn derive(
        source: &dyn SignerSource,
        index: u32,
        profile_index: u32,
    ) -> Result<Self, MnemonicError> {
        let address = source.standard_address(index, profile_index)?;
        Ok(Self::new(address, index))
    }

    #[must_use]
    pub const fn address(&self) -> Address {
        self.address
    }

    /// `i` in `m/44'/60'/x'/0/i`.
    #[must_use]
    pub const fn index(&self) -> u32 {
        self.index
    }
}
