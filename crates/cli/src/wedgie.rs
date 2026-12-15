use alloy_primitives::Address;
#[cfg(feature = "wedgie")]
use edw_core::wedgie::WedgieKeys;
use edw_core::{instance::Instance, profile::ProfileRecord};

#[cfg(not(feature = "wedgie"))]
use crate::failure;

#[cfg(not(feature = "wedgie"))]
pub fn unsupported() -> anyhow::Error {
    failure::usage("this edw was built without wedgie support; rebuild with `--features wedgie`")
}

/// Connects to the wedgie holding `keys`.
#[cfg(feature = "wedgie")]
pub async fn owner(keys: &WedgieKeys) -> Result<edw_core::wedgie::WedgieOwner, anyhow::Error> {
    use edw_core::wedgie::{WedgieDevice, WedgieOwner};

    eprintln!("Connecting to the wedgie...");
    let device = WedgieDevice::connect().await?;
    Ok(WedgieOwner::new(device, keys.clone())?)
}

/// Creates a profile for `safe`, after checking that the connected wedgie's owner contract is
/// its only owner and needs no other approval.
#[cfg(feature = "wedgie")]
pub async fn import(
    instance: &Instance,
    safe: Address,
    profile_index: u32,
    name: Option<String>,
) -> Result<ProfileRecord, anyhow::Error> {
    use edw_core::{external_signer::ExternalSigner, safe::SafeAccount, wedgie::WedgieDevice};

    eprintln!("Connecting to the wedgie...");
    let device = WedgieDevice::connect().await?;
    let keys = device.keys()?;
    let owner = keys.owner();
    let endpoint = instance.rpc().await?;
    SafeAccount::new(safe)
        .check_sole_owner(owner, endpoint.as_ref())
        .await?;
    eprintln!(
        "The wedgie's owner contract {owner} owns Safe {safe}. Its contracts are not audited: \
         keep small amounts only."
    );
    let (_, profile) = instance
        .import_external_profile(ExternalSigner::Wedgie { keys, safe }, profile_index, name)
        .await?;
    instance.add_address_vault(&profile, 0, safe).await?;
    Ok(profile)
}

#[cfg(not(feature = "wedgie"))]
#[expect(
    clippy::unused_async,
    reason = "the same signature as the wedgie build's"
)]
pub async fn import(
    _instance: &Instance,
    _safe: Address,
    _profile_index: u32,
    _name: Option<String>,
) -> Result<ProfileRecord, anyhow::Error> {
    Err(unsupported())
}
