use std::borrow::Cow;

use alloy_primitives::Address;

/// Unique identifier for an asset.
#[derive(Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AssetId {
    Native { chain_id: u64 },
    Erc20 { chain_id: u64, address: Address },
}

/// Metadata for an asset.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AssetMetadata {
    pub name: Cow<'static, str>,
    pub symbol: Cow<'static, str>,
    pub decimals: u8,
}

impl AssetId {
    #[must_use]
    pub const fn native(chain_id: u64) -> Self {
        AssetId::Native { chain_id }
    }

    #[must_use]
    pub const fn erc20(chain_id: u64, address: Address) -> Self {
        AssetId::Erc20 { chain_id, address }
    }

    /// The token contract or `None` for a native asset.
    #[must_use]
    pub const fn address(&self) -> Option<Address> {
        match self {
            AssetId::Native { .. } => None,
            AssetId::Erc20 { address, .. } => Some(*address),
        }
    }
}

impl AssetMetadata {
    #[must_use]
    pub const fn new_const(name: &'static str, symbol: &'static str, decimals: u8) -> Self {
        AssetMetadata {
            name: Cow::Borrowed(name),
            symbol: Cow::Borrowed(symbol),
            decimals,
        }
    }

    pub fn new(
        name: impl Into<Cow<'static, str>>,
        symbol: impl Into<Cow<'static, str>>,
        decimals: u8,
    ) -> Self {
        AssetMetadata {
            name: name.into(),
            symbol: symbol.into(),
            decimals,
        }
    }
}

impl std::fmt::Debug for AssetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AssetId::Native { chain_id } => write!(f, "eip155:{chain_id}/slip44:60"),
            AssetId::Erc20 { chain_id, address } => {
                write!(f, "eip155:{chain_id}/erc20:{address}")
            }
        }
    }
}

impl std::fmt::Display for AssetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AssetId::Native { chain_id } => write!(f, "eip155:{chain_id}/slip44:60"),
            AssetId::Erc20 { chain_id, address } => {
                write!(f, "eip155:{chain_id}/erc20:{address}")
            }
        }
    }
}
