use std::collections::HashSet;

use alloy_primitives::U256;
use edw_primitives::AssetId;

/// Ethereum vault.
///
/// Vaults track observable holdings of various assets. Vaults act as a view-only
/// interface to these holdings and make no assertions about their spendability.
#[async_trait::async_trait]
pub trait Vault: Send + Sync {
    /// Returns the set of assets tracked by the vault.
    async fn assets(&self) -> Result<HashSet<AssetId>, VaultError>;

    /// Returns the vault's holdings of the given asset.
    async fn balance(&self, asset: &AssetId) -> Result<U256, VaultError>;
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum VaultError {
    #[error(transparent)]
    Other(Box<dyn std::error::Error + Send + Sync>),
}
