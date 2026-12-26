use std::collections::BTreeSet;

use alloy_primitives::FixedBytes;
use edw_signer_protocol::{Method, Pairing, PairingRequest, ProfileKey, Request, Response};
use serde::de::DeserializeOwned;

use crate::ExternalSignerError;

#[async_trait::async_trait]
pub trait Transport: Send + Sync {
    /// The reply may be stale or forged; the caller checks it.
    async fn exchange(&self, request: &[u8]) -> Result<Vec<u8>, ExternalSignerError>;
}

/// Compare the seed identity on both screens before trusting the key of profile 0. It does not
/// vouch for the key of any other profile.
pub async fn pair(
    profiles: &[u32],
    transport: &dyn Transport,
) -> Result<Pairing, ExternalSignerError> {
    let method = Method::Pair(PairingRequest {
        profiles: profiles.to_vec(),
    });
    let pairing: Pairing = request(method, transport).await?;

    let requested: BTreeSet<u32> = profiles.iter().copied().collect();
    let paired: BTreeSet<u32> = pairing.profiles().iter().map(ProfileKey::index).collect();
    if paired != requested {
        return Err(ExternalSignerError::OtherProfiles {
            requested: profiles.to_vec(),
        });
    }
    Ok(pairing)
}

pub async fn request<T: DeserializeOwned>(
    method: Method,
    transport: &dyn Transport,
) -> Result<T, ExternalSignerError> {
    let id = random_id();
    let reply = transport.exchange(&Request { id, method }.encode()).await?;
    let response = Response::<T>::decode(&reply)?;
    if response.id != id {
        return Err(ExternalSignerError::OtherRequest);
    }
    response.outcome.map_err(ExternalSignerError::Refused)
}

/// Random, so a reply left over from an earlier run of the wallet does not match. Only 32
/// bits, because JavaScript cannot represent every `u64` exactly.
fn random_id() -> u64 {
    u32::from_be_bytes(FixedBytes::random().0).into()
}
