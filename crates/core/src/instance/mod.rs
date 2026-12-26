use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub use data_dir::DataDir;
use edw_executor_simple::SimpleExecutorError;
use edw_network::{Network, NetworkEndpoint, NetworkEndpointError};
use edw_primitives::NetworkId;
use edw_store::{BackendError, Store, StoreError};
use edw_store_redb::RedbBackend;
use edw_vault_stealth::StealthVaultError;
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::{
    asset::AssetError, fs::create_private_dir, mnemonic::MnemonicError, profile::ProfileError,
};

mod address;
mod assets;
mod data_dir;
mod executors;
mod keys;
mod networks;
mod profiles;
mod services;
mod vaults;

const STORE_FILE: &str = "store.redb";

/// One opened wallet instance: the encrypted store of a single network.
pub struct Instance {
    store: Store,
    network: Network,
    endpoint: OnceCell<Arc<dyn NetworkEndpoint>>,
}

#[derive(Debug, thiserror::Error)]
pub enum InstanceError {
    #[error(transparent)]
    Asset(#[from] AssetError),
    #[error("no wallet instance for {network_id} at {}", dir.display())]
    NotFound { network_id: NetworkId, dir: PathBuf },
    #[error("error opening the store at {}", dir.display())]
    Open {
        dir: PathBuf,
        #[source]
        source: BackendError,
    },
    #[error("error creating the store")]
    Create(#[source] StoreError),
    #[error("error unlocking the store")]
    Unlock(#[source] StoreError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("the {0} instance has no network record; run `edw unlock --network {0}`")]
    MissingNetwork(NetworkId),
    #[error("RPC config name cannot be empty")]
    EmptyRpcConfigName,
    #[error("RPC config `{0}` already exists")]
    DuplicateRpcConfig(String),
    #[error("rpc config `{0}` not found")]
    RpcConfigNotFound(Uuid),
    #[error("no RPC config; add one with `edw network rpc add <name> --url <url>`")]
    NoRpcConfigs,
    #[error("bundler URL `{0}` is already configured")]
    DuplicateBundlerUrl(String),
    #[error("no bundler URL `{0}`")]
    UnknownBundlerUrl(String),
    #[error("the last bundler URL cannot be removed; add another first")]
    LastBundlerUrl,
    #[error("RPC config `{name}` cannot be used for {network_id}")]
    UnusableRpcConfig {
        name: String,
        network_id: NetworkId,
        #[source]
        source: NetworkEndpointError,
    },
    #[error(transparent)]
    Endpoint(#[from] NetworkEndpointError),
    #[error(transparent)]
    Executor(#[from] SimpleExecutorError),
    #[error(transparent)]
    Mnemonic(#[from] MnemonicError),
    #[error(transparent)]
    Profile(#[from] ProfileError),
    #[error(transparent)]
    StealthVault(#[from] StealthVaultError),
    #[error(transparent)]
    Erc20(#[from] edw_erc20::Erc20Error),
}

impl Instance {
    /// Opens the existing instance for `network_id`. Creates nothing.
    pub async fn open(
        data_dir: &DataDir,
        network_id: NetworkId,
        password: &[u8],
    ) -> Result<Self, InstanceError> {
        let dir = data_dir.instance_dir(network_id);
        if !data_dir.has_instance(network_id) {
            return Err(InstanceError::NotFound { network_id, dir });
        }
        let store = Store::unlock(Self::backend(&dir)?, password)
            .await
            .map_err(InstanceError::Unlock)?;
        let network = store
            .begin_read()
            .await?
            .get(&keys::NETWORK)
            .await?
            .ok_or(InstanceError::MissingNetwork(network_id))?;
        Ok(Self {
            store,
            network,
            endpoint: OnceCell::new(),
        })
    }

    /// Opens the instance for `network_id`, and creates one on first use.
    ///
    /// Records the network on first use. Mainnet and Sepolia also start with an active public
    /// RPC config, and the public bundler.
    pub async fn open_or_create(
        data_dir: &DataDir,
        network_id: NetworkId,
        password: &[u8],
    ) -> Result<Self, InstanceError> {
        let dir = data_dir.instance_dir(network_id);
        let exists = data_dir.has_instance(network_id);
        let store = if exists {
            Store::unlock(Self::backend(&dir)?, password)
                .await
                .map_err(InstanceError::Unlock)?
        } else {
            Self::create(&dir, password).await?
        };

        let mut tx = store.begin_write().await?;
        let network = if let Some(network) = tx.get(&keys::NETWORK).await? {
            network
        } else {
            let network = Network::new(network_id);
            tx.set(&keys::NETWORK, &network)?;
            network
        };
        tx.commit().await?;

        let instance = Self {
            store,
            network,
            endpoint: OnceCell::new(),
        };
        if !exists {
            instance.install_default_rpc_config().await?;
            instance.install_default_bundler_config().await?;
        }
        Ok(instance)
    }

    #[must_use]
    pub const fn network(&self) -> &Network {
        &self.network
    }

    /// An instance over an in-memory store, for tests that exercise its logic.
    #[cfg(test)]
    async fn in_memory(network_id: NetworkId) -> Self {
        Self {
            network: Network::new(network_id),
            store: Store::create(RedbBackend::in_memory(), b"password")
                .await
                .unwrap(),
            endpoint: OnceCell::new(),
        }
    }

    async fn create(dir: &Path, password: &[u8]) -> Result<Store, InstanceError> {
        let result = Store::create(Self::backend(dir)?, password).await;
        if result.is_err() {
            let _ = std::fs::remove_file(dir.join(STORE_FILE));
        }
        result.map_err(InstanceError::Create)
    }

    fn backend(dir: &Path) -> Result<RedbBackend, InstanceError> {
        create_private_dir(dir)
            .map_err(BackendError::new)
            .and_then(|()| RedbBackend::open(dir.join(STORE_FILE)))
            .map_err(|source| InstanceError::Open {
                dir: dir.to_path_buf(),
                source,
            })
    }
}
