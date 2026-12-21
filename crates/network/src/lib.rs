#![doc = include_str!("../README.md")]

use std::num::NonZeroU64;

pub use alloy::SimpleNetworkEndpoint;
use edw_primitives::NetworkId;
pub use endpoint::{NetworkEndpoint, NetworkEndpointError};
pub use presets::NetworkPreset;
pub use rpc_config::{RpcConfig, RpcConfigKind};
use serde::{Deserialize, Serialize};

pub mod alloy;
pub mod bundler_config;
pub mod endpoint;
pub mod http;
mod logs;
pub mod presets;
pub mod rpc_config;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub const DEFAULT_EVENT_BLOCK_RANGE: NonZeroU64 = NonZeroU64::new(500).expect("non-zero");

/// Native asset of a network without a preset.
const DEFAULT_NATIVE_ASSET: &str = "eth";

/// A chain the wallet operates on. Each network is a separate wallet instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Network {
    pub id: NetworkId,
    pub native_asset: String,
}

impl Network {
    /// The preset's network, or one with a generic native asset for any other id.
    #[must_use]
    pub fn new(id: NetworkId) -> Self {
        NetworkPreset::from_network_id(id).map_or_else(
            || Self {
                id,
                native_asset: DEFAULT_NATIVE_ASSET.to_string(),
            },
            NetworkPreset::network,
        )
    }
}
