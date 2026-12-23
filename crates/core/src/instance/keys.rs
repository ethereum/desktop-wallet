use edw_network::{Network, RpcConfig};
use edw_store::Key;
use edw_vault_stealth::StealthScan;

use crate::{
    asset::{Erc20Asset, ProfileAssets},
    keyring::Keyring,
    profile::{ProfileIndex, ProfileRecord},
    vault::{DerivedAddress, VaultRecord},
};

pub const NETWORK: Key<Network> = Key::new("network");
pub const RPC_CONFIGS: Key<Vec<RpcConfig>> = Key::new("rpcConfigs");
pub const ACTIVE_RPC_CONFIG: Key<String> = Key::new("activeRpcConfig");
pub const BUNDLER_CONFIG: Key<Vec<String>> = Key::new("bundlerConfig");

pub const ERC20S: Key<Vec<Erc20Asset>> = Key::new("erc20s");

pub const KEYRING: Key<Keyring> = Key::new("keyring");
pub const PROFILES: Key<ProfileIndex> = Key::new("profiles");

pub fn profile_assets(profile: &ProfileRecord) -> Key<ProfileAssets> {
    profile_key("assets", profile)
}

pub fn next_address(profile: &ProfileRecord) -> Key<u32> {
    profile_key("nextAddress", profile)
}

pub fn vaults(profile: &ProfileRecord) -> Key<Vec<VaultRecord>> {
    profile_key("vaults", profile)
}

pub fn derived_address(vault: &VaultRecord) -> Key<DerivedAddress> {
    Key::new("derivedAddress").with(vault.id)
}

pub fn stealth_scan(profile: &ProfileRecord) -> Key<StealthScan> {
    profile_key("stealthScan", profile)
}

fn profile_key<T>(name: &'static str, profile: &ProfileRecord) -> Key<T> {
    Key::new(name)
        .with(profile.mnemonic_index.to_le_bytes())
        .with(profile.profile_index.to_le_bytes())
}
