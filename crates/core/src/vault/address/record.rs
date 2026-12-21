use alloy_primitives::Address;
use serde::{Deserialize, Serialize};

/// A profile's standard address and where it was derived.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedAddress {
    pub address: Address,
    /// `i` in `m/44'/60'/x'/0/i`.
    pub index: u32,
}
