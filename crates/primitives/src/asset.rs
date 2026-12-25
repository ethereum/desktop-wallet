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
    pub const fn native(chain_id: u64) -> Self {
        AssetId::Native { chain_id }
    }

    pub const fn erc20(chain_id: u64, address: Address) -> Self {
        AssetId::Erc20 { chain_id, address }
    }
}

impl AssetMetadata {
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
            AssetId::Native { chain_id } => write!(f, "eip155:{}/slip44:60", chain_id),
            AssetId::Erc20 { chain_id, address } => {
                write!(f, "eip155:{}/erc20:{}", chain_id, address)
            }
        }
    }
}

impl std::fmt::Display for AssetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AssetId::Native { chain_id } => write!(f, "eip155:{}/slip44:60", chain_id),
            AssetId::Erc20 { chain_id, address } => {
                write!(f, "eip155:{}/erc20:{}", chain_id, address)
            }
        }
    }
}
