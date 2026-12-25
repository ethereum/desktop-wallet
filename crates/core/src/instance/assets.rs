use std::collections::BTreeSet;

use alloy_primitives::utils::Unit;
use edw_erc20::{Erc20, Erc20Error};
use edw_primitives::{AssetId, AssetMetadata};
use edw_store::WriteTx;
use futures::future::join3;

use crate::{
    asset::{Asset, AssetError},
    instance::{
        Instance, InstanceError,
        keys::{ASSETS, profile_assets},
    },
    profile::ProfileRecord,
};

const UNKNOWN: &str = "UNKNOWN";

impl Instance {
    /// Returns the list of assets tracked by the instance
    pub async fn assets(&self) -> Result<Vec<Asset>, InstanceError> {
        let mut tx = self.store.begin_read().await?;
        let assets = tx.get(&ASSETS).await?.unwrap_or_default();
        Ok(assets
            .into_iter()
            .map(|(id, metadata)| Asset::new(id, metadata))
            .collect())
    }

    /// Returns the list of assets tracked by `profile`.
    pub async fn profile_assets(
        &self,
        profile: &ProfileRecord,
    ) -> Result<Vec<Asset>, InstanceError> {
        let mut tx = self.store.begin_read().await?;
        let registry = tx.get(&ASSETS).await?.unwrap_or_default();
        let tracked = tx.get(&profile_assets(profile)).await?.unwrap_or_default();

        Ok(tracked
            .into_iter()
            .map(|id| match registry.get(&id) {
                Some(metadata) => Ok(Asset::new(id, metadata.clone())),
                None => Err(AssetError::Unregistered(id)),
            })
            .collect::<Result<_, _>>()?)
    }

    pub async fn track_asset(
        &self,
        profile: &ProfileRecord,
        id: AssetId,
    ) -> Result<Asset, InstanceError> {
        let metadata = match self.registered_metadata(id).await? {
            Some(metadata) => metadata,
            None => self.asset_metadata(id).await?,
        };

        let mut tx = self.store.begin_write().await?;
        let mut registry = tx.get(&ASSETS).await?.unwrap_or_default();
        let mut tracked = tx.get(&profile_assets(profile)).await?.unwrap_or_default();

        let metadata = registry.entry(id).or_insert(metadata).clone();
        tracked.insert(id);

        tx.set(&ASSETS, &registry)?;
        tx.set(&profile_assets(profile), &tracked)?;
        tx.commit().await?;

        Ok(Asset::new(id, metadata))
    }

    pub async fn untrack_asset(
        &self,
        profile: &ProfileRecord,
        id: AssetId,
    ) -> Result<(), InstanceError> {
        if let AssetId::Native { .. } = id {
            return Err(AssetError::NativeAlwaysTracked.into());
        }

        let mut tx = self.store.begin_write().await?;
        let mut tracked = tx.get(&profile_assets(profile)).await?.unwrap_or_default();

        if !tracked.remove(&id) {
            return Err(AssetError::NotTracked(id).into());
        }

        tx.set(&profile_assets(profile), &tracked)?;
        tx.commit().await?;

        Ok(())
    }

    /// Registers the network's default assets and has the new `profile` track them.
    pub(super) async fn seed_assets(
        &self,
        tx: &mut WriteTx<'_>,
        profile: &ProfileRecord,
    ) -> Result<(), InstanceError> {
        let mut registry = tx.get(&ASSETS).await?.unwrap_or_default();
        let mut tracked = BTreeSet::new();
        for asset in Asset::default_assets(self.network.id) {
            tracked.insert(asset.id());
            registry
                .entry(asset.id())
                .or_insert_with(|| asset.metadata().clone());
        }

        tx.set(&ASSETS, &registry)?;
        tx.set(&profile_assets(profile), &tracked)?;
        Ok(())
    }

    async fn registered_metadata(
        &self,
        id: AssetId,
    ) -> Result<Option<AssetMetadata>, InstanceError> {
        let mut tx = self.store.begin_read().await?;
        let registry = tx.get(&ASSETS).await?.unwrap_or_default();
        Ok(registry.get(&id).cloned())
    }

    async fn asset_metadata(&self, id: AssetId) -> Result<AssetMetadata, InstanceError> {
        let AssetId::Erc20 { chain_id, address } = id else {
            return Err(AssetError::Unregistered(id).into());
        };
        if chain_id != self.network.id.0 {
            return Err(AssetError::WrongNetwork {
                id,
                network: self.network.id,
            }
            .into());
        }

        let rpc = self.rpc().await?;

        let contract = Erc20::new(&*rpc, address);
        let (name, symbol, decimals) =
            join3(contract.name(), contract.symbol(), contract.decimals()).await;

        let decimals = match decimals {
            Ok(decimals) if decimals <= Unit::MAX.get() => decimals,
            Ok(_) | Err(Erc20Error::AbiError(_)) => {
                return Err(AssetError::NoDecimals(address).into());
            }
            Err(error) => return Err(error.into()),
        };

        Ok(AssetMetadata::new(
            or_unknown(name)?,
            or_unknown(symbol)?,
            decimals,
        ))
    }
}

/// Replaces undecodable text with `UNKNOWN`.
fn or_unknown(text: Result<String, Erc20Error>) -> Result<String, Erc20Error> {
    match text {
        Err(Erc20Error::AbiError(_)) => Ok(UNKNOWN.to_string()),
        text => text,
    }
}

#[cfg(test)]
mod tests {
    use edw_primitives::NetworkId;

    use super::*;

    async fn seeded(network: NetworkId) -> (Instance, ProfileRecord) {
        let instance = Instance::in_memory(network).await;
        let (_, profile) = instance.generate_profile(false, 0, None).await.unwrap();
        (instance, profile)
    }

    #[tokio::test]
    async fn a_network_without_token_defaults_still_tracks_its_native_asset() {
        let (instance, profile) = seeded(NetworkId(1337)).await;
        let tracked = instance.profile_assets(&profile).await.unwrap();
        let ids: Vec<AssetId> = tracked.iter().map(Asset::id).collect();
        assert_eq!(ids, [AssetId::native(1337)]);
    }

    #[tokio::test]
    async fn renaming_a_profile_keeps_its_choices() {
        let (instance, profile) = seeded(NetworkId::MAINNET).await;
        let token = Asset::default_assets(NetworkId::MAINNET)[1].id();
        instance.untrack_asset(&profile, token).await.unwrap();

        let renamed = instance
            .set_profile_name(0, 0, Some("renamed".into()))
            .await
            .unwrap();

        let tracked = instance.profile_assets(&renamed).await.unwrap();
        assert!(tracked.iter().all(|asset| asset.id() != token));
    }

    #[tokio::test]
    async fn the_native_asset_cannot_be_untracked() {
        let (instance, profile) = seeded(NetworkId::MAINNET).await;
        let result = instance.untrack_asset(&profile, AssetId::native(1)).await;
        assert!(matches!(
            result,
            Err(InstanceError::Asset(AssetError::NativeAlwaysTracked))
        ));
    }
}
