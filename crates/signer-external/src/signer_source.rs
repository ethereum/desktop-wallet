use alloy_primitives::Address;
use edw_signer::{SignerError, SignerSource};
use edw_signer_protocol::Pairing;
use serde::{Deserialize, Serialize};

use crate::ExternalSignerError;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalSignerSource(Pairing);

impl From<Pairing> for ExternalSignerSource {
    fn from(pairing: Pairing) -> Self {
        Self(pairing)
    }
}

impl SignerSource for ExternalSignerSource {
    fn standard_address(
        &self,
        address_index: u32,
        profile_index: u32,
    ) -> Result<Address, SignerError> {
        self.0
            .profiles()
            .iter()
            .find(|key| key.index() == profile_index)
            .ok_or(ExternalSignerError::UnpairedProfile(profile_index))?
            .standard_address(address_index)
            .map_err(SignerError::other)
    }
}
