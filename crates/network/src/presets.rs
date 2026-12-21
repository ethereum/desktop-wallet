use edw_primitives::NetworkId;
use strum::{EnumIter, IntoEnumIterator};

use crate::Network;

/// A network known by name. Mainnet and Sepolia start on a public RPC; any other network waits
/// for one the user adds.
///
/// An instance opens for any [`NetworkId`], with or without a preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter)]
pub enum NetworkPreset {
    Mainnet,
    Sepolia,
    Local,
}

impl NetworkPreset {
    #[must_use]
    pub fn from_network_id(network_id: NetworkId) -> Option<Self> {
        Self::iter().find(|preset| preset.network_id() == network_id)
    }

    #[must_use]
    pub const fn network_id(self) -> NetworkId {
        match self {
            Self::Mainnet => NetworkId::MAINNET,
            Self::Sepolia => NetworkId::SEPOLIA,
            Self::Local => NetworkId::LOCAL,
        }
    }

    /// The public RPC URL a new wallet on this network starts with.
    #[must_use]
    pub const fn default_rpc_url(self) -> Option<&'static str> {
        match self {
            Self::Mainnet => Some("https://ethereum.publicnode.com"),
            Self::Sepolia => Some("https://ethereum-sepolia-rpc.publicnode.com"),
            Self::Local => None,
        }
    }

    #[must_use]
    pub fn network(self) -> Network {
        let native_asset = match self {
            Self::Mainnet => "eth",
            Self::Sepolia => "sepEth",
            Self::Local => "devEth",
        };
        Network {
            id: self.network_id(),
            native_asset: native_asset.to_string(),
        }
    }
}
