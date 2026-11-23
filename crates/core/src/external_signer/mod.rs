use alloy_primitives::Address;
use serde::{Deserialize, Serialize};

use crate::signer::ledger::{LedgerAccount, LedgerAccountError, LedgerDevice, LedgerNoteSigner};

pub mod db;

/// A keyring entry for keys held outside the wallet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalSignerRecord {
    pub index: u32,
    pub signer: ExternalSigner,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExternalSigner {
    /// A Ledger running the Ethereum app, identified by its address at `m/44'/60'/0'/0/0`.
    Ledger { identity: Address },
}

impl ExternalSignerRecord {
    /// Connects to this signer's device.
    ///
    /// # Errors
    /// Returns [`LedgerAccountError::WrongDevice`] if the connected Ledger is not this one, and
    /// otherwise as [`LedgerDevice::connect`] and [`LedgerDevice::identity`].
    pub async fn connect_device(&self) -> Result<LedgerDevice, LedgerAccountError> {
        let ExternalSigner::Ledger { identity } = self.signer;
        let device = LedgerDevice::connect().await?;
        if device.identity().await? != identity {
            return Err(LedgerAccountError::WrongDevice);
        }
        Ok(device)
    }

    /// Connects to the signer for standard address `address_index` of `profile_index`.
    ///
    /// # Errors
    /// As [`Self::connect_device`] and [`LedgerDevice::account`].
    pub async fn connect(
        &self,
        address_index: u32,
        profile_index: u32,
    ) -> Result<LedgerAccount, LedgerAccountError> {
        self.connect_device()
            .await?
            .account(address_index, profile_index)
            .await
    }

    /// Connects to the signer for the Tornado note key of `profile_index`.
    ///
    /// # Errors
    /// As [`Self::connect_device`] and [`LedgerDevice::note_signer`].
    pub async fn connect_notes(
        &self,
        profile_index: u32,
    ) -> Result<LedgerNoteSigner, LedgerAccountError> {
        self.connect_device()
            .await?
            .note_signer(profile_index)
            .await
    }
}
