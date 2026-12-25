use std::collections::{BTreeMap, BTreeSet};

use edw_network::{Network, RpcConfig};
use edw_primitives::{AssetId, AssetMetadata};
use edw_store::Key;
use uuid::Uuid;

use crate::{
    keyring::Keyring,
    profile::{ProfileIndex, ProfileRecord},
    vault::{AddressVaultRecord, StealthVaultRecord},
};

pub const NETWORK: Key<Network> = Key::new("network");
pub const ACTIVE_RPC_CONFIG: Key<Uuid> = Key::new("activeRpcConfig");
pub const RPC_CONFIGS: Key<BTreeMap<Uuid, RpcConfig>> = Key::new("rpcConfigs");
pub const BUNDLER_CONFIG: Key<Vec<String>> = Key::new("bundlerConfig");

pub const ASSETS: Key<BTreeMap<AssetId, AssetMetadata>> = Key::new("assets");

pub const KEYRING: Key<Keyring> = Key::new("keyring");
pub const PROFILES: Key<ProfileIndex> = Key::new("profiles");

pub fn profile_assets(profile: &ProfileRecord) -> Key<BTreeSet<AssetId>> {
    profile_key("assets", profile)
}

pub fn next_address(profile: &ProfileRecord) -> Key<u32> {
    profile_key("nextAddress", profile)
}

pub fn address_vaults(profile: &ProfileRecord) -> Key<Vec<AddressVaultRecord>> {
    profile_key("addressVaults", profile)
}

pub fn stealth_vault(profile: &ProfileRecord) -> Key<StealthVaultRecord> {
    profile_key("stealthVault", profile)
}

fn profile_key<T>(name: &'static str, profile: &ProfileRecord) -> Key<T> {
    Key::new(name)
        .with(profile.mnemonic_index.to_le_bytes())
        .with(profile.profile_index.to_le_bytes())
}
