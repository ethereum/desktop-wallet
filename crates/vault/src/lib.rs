#![doc = include_str!("../README.md")]

use std::fmt;

use alloy_primitives::U256;
use edw_primitives::AssetId;

/// Ethereum vault.
///
/// Vaults track observable holdings of various assets. Vaults act as a view-only
/// interface to these holdings and make no assertions about their spendability.
#[async_trait::async_trait]
pub trait Vault: Send + Sync {
    /// Whether the vault's holdings count toward the public or the private total.
    fn visibility(&self) -> Visibility;

    /// Returns the vault's holdings of the given asset.
    async fn balance(&self, asset: &AssetId) -> Result<U256, VaultError>;
}

/// Whether a vault's holdings can be read from the chain by anyone who knows its address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(rename_all = "lowercase")
)]
pub enum Visibility {
    Public,
    Private,
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum VaultError {
    #[error(transparent)]
    Other(Box<dyn std::error::Error + Send + Sync>),
}

impl fmt::Display for Visibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Visibility::Public => write!(f, "public"),
            Visibility::Private => write!(f, "private"),
        }
    }
}
