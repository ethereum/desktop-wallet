use std::{collections::BTreeMap, sync::Arc};

use edw_network::{NetworkEndpoint, RpcConfig};
use tokio::sync::OnceCell;
use uuid::Uuid;

use super::{Instance, InstanceError, keys};

impl Instance {
    /// Sets the network endpoint for this instance.
    ///
    /// # Panics
    ///
    /// Panics if the endpoint was already set.
    #[cfg(test)]
    #[must_use]
    pub fn with_endpoint(self, endpoint: Arc<dyn NetworkEndpoint>) -> Self {
        let was_unset = self.endpoint.set(endpoint).is_ok();
        assert!(was_unset, "endpoint already set");
        self
    }

    /// Returns the active RPC endpoint for this instance.
    ///
    /// The first time this is called it will attempt to connect to the active RPC's config.
    pub async fn rpc(&self) -> Result<Arc<dyn NetworkEndpoint>, InstanceError> {
        self.endpoint
            .get_or_try_init(|| self.connect_active_rpc())
            .await
            .cloned()
    }

    /// Returns all RPC configs for this instance.
    pub async fn rpc_configs(&self) -> Result<BTreeMap<Uuid, RpcConfig>, InstanceError> {
        let mut tx = self.store.begin_read().await?;
        Ok(tx.get(&keys::RPC_CONFIGS).await?.unwrap_or_default())
    }

    /// Returns the active RPC config for this instance, if any.
    pub async fn active_rpc_config(&self) -> Result<Option<(Uuid, RpcConfig)>, InstanceError> {
        let mut tx = self.store.begin_read().await?;
        let Some(uuid) = tx.get(&keys::ACTIVE_RPC_CONFIG).await? else {
            return Ok(None);
        };

        let mut configs = tx.get(&keys::RPC_CONFIGS).await?.unwrap_or_default();
        let config = configs
            .remove(&uuid)
            .ok_or(InstanceError::RpcConfigNotFound(uuid))?;
        Ok(Some((uuid, config)))
    }

    /// Adds a new RPC config to this instance.
    ///
    /// If there is no active RPC config, the provided `config` will be set as active.
    pub async fn add_rpc_config(&self, config: RpcConfig) -> Result<Uuid, InstanceError> {
        let config_id = Uuid::new_v4();

        let mut tx = self.store.begin_write().await?;
        let mut configs = tx.get(&keys::RPC_CONFIGS).await?.unwrap_or_default();
        configs.insert(config_id, config);

        if tx.get(&keys::ACTIVE_RPC_CONFIG).await?.is_none() {
            tx.set(&keys::ACTIVE_RPC_CONFIG, &config_id)?;
        }

        tx.set(&keys::RPC_CONFIGS, &configs)?;
        tx.commit().await?;
        Ok(config_id)
    }

    /// Activates the RPC config with the given `config_id`.
    ///
    /// Resets the active RPC endpoint so that future calls to `rpc()` will connect to the new active config.
    pub async fn activate_rpc_config(&mut self, config_id: Uuid) -> Result<(), InstanceError> {
        let mut tx = self.store.begin_write().await?;
        let configs = tx.get(&keys::RPC_CONFIGS).await?.unwrap_or_default();
        if !configs.contains_key(&config_id) {
            return Err(InstanceError::RpcConfigNotFound(config_id));
        }
        tx.set(&keys::ACTIVE_RPC_CONFIG, &config_id)?;
        tx.commit().await?;

        self.endpoint = OnceCell::new();

        Ok(())
    }

    async fn connect_active_rpc(&self) -> Result<Arc<dyn NetworkEndpoint>, InstanceError> {
        let Some((_, config)) = self.active_rpc_config().await? else {
            return Err(InstanceError::NoRpcConfigs);
        };
        let endpoint = config.connect()?;

        self.verify_endpoint(&config, &endpoint).await?;
        Ok(endpoint)
    }

    async fn verify_endpoint(
        &self,
        config: &RpcConfig,
        endpoint: &Arc<dyn NetworkEndpoint>,
    ) -> Result<(), InstanceError> {
        endpoint
            .verify_network_id(self.network.id)
            .await
            .map_err(|source| InstanceError::UnusableRpcConfig {
                name: config.name.clone(),
                network_id: self.network.id,
                source,
            })?;
        Ok(())
    }

    /// The public RPC for this network, recorded and made active. No-op when this network has none.
    pub(super) async fn install_default_rpc_config(&self) -> Result<(), InstanceError> {
        let Some(config) = RpcConfig::public_default(self.network.id) else {
            return Ok(());
        };
        self.add_rpc_config(config).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use alloy_transport::mock::Asserter;
    use edw_network::test_support::mocked_provider;
    use edw_primitives::NetworkId;

    use super::*;

    #[tokio::test]
    async fn mainnet_instance_defaults_to_publicnode() {
        let instance = Instance::in_memory(NetworkId(1)).await;
        instance.install_default_rpc_config().await.unwrap();

        let (_, active) = instance.active_rpc_config().await.unwrap().unwrap();
        assert_eq!(active.name, "publicnode");
    }

    #[tokio::test]
    async fn local_instance_has_no_default_rpc_config() {
        let instance = Instance::in_memory(NetworkId(1337)).await;
        instance.install_default_rpc_config().await.unwrap();

        assert!(instance.rpc_configs().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn activating_an_rpc_config_drops_connected() {
        let mut instance = Instance::in_memory(NetworkId(1))
            .await
            .with_endpoint(mocked_provider(&Asserter::new()));
        instance.install_default_rpc_config().await.unwrap();
        let (id, _) = instance.active_rpc_config().await.unwrap().unwrap();

        instance.activate_rpc_config(id).await.unwrap();

        assert!(instance.endpoint.get().is_none());
    }
}
