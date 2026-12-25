use alloy_primitives::Address;
use serde::{Deserialize, Serialize};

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
