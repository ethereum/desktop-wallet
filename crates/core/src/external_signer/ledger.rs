use std::sync::Arc;

use alloy_primitives::Address;
use edw_network::NetworkEndpoint;
use edw_signer::EcdsaSigner;
use edw_signer_ledger::LedgerDevice;

use super::{ExternalSignerError, SeedDevice};
use crate::mnemonic::{
    MnemonicError,
    scan::{EoaScan, scan_with},
};

#[async_trait::async_trait]
impl SeedDevice for LedgerDevice {
    async fn account(
        &self,
        address_index: u32,
        profile_index: u32,
    ) -> Result<Arc<dyn EcdsaSigner>, ExternalSignerError> {
        Ok(Arc::new(
            LedgerDevice::account(self, address_index, profile_index).await?,
        ))
    }

    async fn standard_address(
        &self,
        address_index: u32,
        profile_index: u32,
    ) -> Result<Address, ExternalSignerError> {
        Ok(self.read_address(address_index, profile_index).await?)
    }

    async fn scan_standard_eoas(
        &self,
        profile_index: u32,
        endpoint: &dyn NetworkEndpoint,
    ) -> Result<EoaScan, ExternalSignerError> {
        scan_with(
            |address_index| self.standard_address(address_index, profile_index),
            |address| async move {
                Ok(endpoint
                    .has_activity(address)
                    .await
                    .map_err(MnemonicError::from)?)
            },
        )
        .await
    }
}
