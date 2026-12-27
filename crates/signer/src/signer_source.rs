use alloy_primitives::Address;

use crate::SignerError;

/// Derives the addresses of one seed, without prompting the user.
pub trait SignerSource: Send + Sync {
    /// The address at `m/44'/60'/<profile_index>'/0/<address_index>`.
    fn standard_address(
        &self,
        address_index: u32,
        profile_index: u32,
    ) -> Result<Address, SignerError>;
}
