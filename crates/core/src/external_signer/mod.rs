use std::sync::Arc;

use alloy_primitives::Address;
use serde::{Deserialize, Serialize};

use crate::{
    mnemonic::scan::EoaScan,
    network::NetworkEndpoint,
    signer::{
        Signer,
        ledger::{LedgerAccountError, LedgerDevice},
    },
    wedgie::WedgieKeys,
};

pub mod db;
mod ledger;

/// A connected device that holds a profile's seed, in place of its recovery phrase.
///
/// One value is one connection: a command makes every signer it needs from it.
///
/// # Errors
/// Every method fails with the device's own error inside [`ExternalSignerError`]: not ready
/// (locked, or its app closed), an index of 2^31 or more, or any other device failure.
/// [`Self::scan_standard_eoas`] also fails when the endpoint cannot report an address's
/// activity.
#[async_trait::async_trait]
pub trait SeedDevice: Send + Sync {
    /// The signer for standard address `address_index` of `profile_index`.
    async fn account(
        &self,
        address_index: u32,
        profile_index: u32,
    ) -> Result<Arc<dyn Signer>, ExternalSignerError>;

    /// Reads standard address `address_index` of `profile_index`, without a prompt on the device.
    async fn standard_address(
        &self,
        address_index: u32,
        profile_index: u32,
    ) -> Result<Address, ExternalSignerError>;

    /// [`crate::mnemonic::Mnemonic::scan_standard_eoas`], reading each address from the device.
    async fn scan_standard_eoas(
        &self,
        profile_index: u32,
        endpoint: &dyn NetworkEndpoint,
    ) -> Result<EoaScan, ExternalSignerError>;
}

/// A keyring entry for keys held outside the wallet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalSignerRecord {
    pub index: u32,
    pub signer: ExternalSigner,
}

// Postcard stores the variant by position: append new variants, never reorder them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExternalSigner {
    /// A Ledger running EDW Signer, identified by its address at `m/44'/60'/0'/0/0`.
    Ledger { identity: Address },
    /// A wedgie running PQ Safe Signer, the sole owner of `safe` through its two keys.
    Wedgie { keys: WedgieKeys, safe: Address },
}

/// A connected [`ExternalSigner`], by what its keys can do.
pub enum ExternalSignerDevice {
    /// A device that holds a BIP-39 seed.
    Seed(Box<dyn SeedDevice>),
}

#[derive(Debug, thiserror::Error)]
pub enum ExternalSignerError {
    #[error(transparent)]
    Ledger(#[from] LedgerAccountError),
}

impl ExternalSigner {
    /// The address at `m/44'/60'/0'/0/0` of the BIP-39 seed this signer holds.
    ///
    /// A recovery phrase of the same seed has the same address. `None` means the signer holds no
    /// such seed, so the keyring's duplicate-seed checks skip it.
    #[must_use]
    pub const fn seed_identity(&self) -> Option<Address> {
        match self {
            Self::Ledger { identity } => Some(*identity),
            Self::Wedgie { .. } => None,
        }
    }
}

impl ExternalSignerRecord {
    /// Connects to this signer's device and checks that it is this one.
    ///
    /// # Errors
    /// Fails with the device's own error inside [`ExternalSignerError`]: not ready (none found,
    /// locked, or its app closed), a device that holds other keys than this record, or any other
    /// device failure.
    pub async fn connect(&self) -> Result<ExternalSignerDevice, ExternalSignerError> {
        match self.signer {
            ExternalSigner::Ledger { identity } => {
                let device = LedgerDevice::connect().await?;
                if device.identity().await? != identity {
                    return Err(LedgerAccountError::WrongDevice.into());
                }
                Ok(ExternalSignerDevice::Seed(Box::new(device)))
            }
            ExternalSigner::Wedgie { .. } => Err(LedgerAccountError::NotLedger.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use alloy_primitives::hex;

    use super::*;

    /// A Ledger record as keyrings written before the wedgie variant store it.
    #[test]
    fn a_stored_ledger_record_still_decodes() {
        let stored = hex!("0300141111111111111111111111111111111111111111");
        let record = ExternalSignerRecord {
            index: 3,
            signer: ExternalSigner::Ledger {
                identity: Address::repeat_byte(0x11),
            },
        };

        assert_eq!(
            postcard::from_bytes::<ExternalSignerRecord>(&stored).unwrap(),
            record
        );
    }
}
