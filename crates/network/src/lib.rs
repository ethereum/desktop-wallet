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

/// A chain the wallet operates on. Each network is a separate wallet instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Network {
    pub id: NetworkId,
}

impl Network {
    #[must_use]
    pub const fn new(id: NetworkId) -> Self {
        Self { id }
    }
}
