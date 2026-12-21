use std::sync::Arc;

use alloy_primitives::Address;
use edw_network::NetworkEndpoint;

use super::{ExternalSignerError, SeedDevice};
use crate::{
    mnemonic::scan::EoaScan,
    signer::{Signer, ledger::LedgerDevice},
};

#[async_trait::async_trait]
impl SeedDevice for LedgerDevice {
    async fn account(
        &self,
        address_index: u32,
        profile_index: u32,
    ) -> Result<Arc<dyn Signer>, ExternalSignerError> {
        Ok(Arc::new(
            self.ledger_account(address_index, profile_index).await?,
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
        Ok(self.scan(profile_index, endpoint).await?)
    }
}
