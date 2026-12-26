use edw_vault_stealth::StealthScan;
use serde::{Deserialize, Serialize};

use crate::vault::DerivedAddress;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddressVaultRecord {
    pub inner: DerivedAddress,
}

#[derive(Serialize, Deserialize)]
pub struct StealthVaultRecord {
    pub inner: StealthScan,
}
