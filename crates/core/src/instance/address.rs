use edw_network::NetworkEndpoint;

use super::{Instance, InstanceError, keys};
use crate::{
    derived_address::DerivedAddress,
    mnemonic::{MnemonicError, scan::MAX_INDEX},
    profile::ProfileRecord,
};

impl Instance {
    /// The next clean unstored standard address for `profile`.
    ///
    /// Does not store it. A failed command can ask again and receive the same address.
    ///
    /// # Errors
    /// Returns an error if every index up to [`MAX_INDEX`] has been stored or has activity.
    pub async fn fresh_address(
        &self,
        profile: &ProfileRecord,
        endpoint: &dyn NetworkEndpoint,
    ) -> Result<DerivedAddress, InstanceError> {
        let source = self.signer_source(profile).await?;
        for index in self.next_fresh_index(profile).await?..MAX_INDEX {
            let address = DerivedAddress::derive(source.as_ref(), index, profile.profile_index)?;
            if !endpoint.has_activity(address.address()).await? {
                return Ok(address);
            }
        }
        Err(MnemonicError::ScanLimit(MAX_INDEX).into())
    }

    /// The lowest index [`Self::commit_fresh_address`] has not recorded as handed out.
    pub async fn next_fresh_index(&self, profile: &ProfileRecord) -> Result<u32, InstanceError> {
        let mut tx = self.store.begin_read().await?;
        Ok(tx.get(&keys::next_address(profile)).await?.unwrap_or(0))
    }

    /// Records `index` as handed out, and every lower unstored index with it.
    ///
    /// # Errors
    /// Returns an error if the profile record cannot be written.
    pub async fn commit_fresh_address(
        &self,
        profile: &ProfileRecord,
        index: u32,
    ) -> Result<(), InstanceError> {
        let key = keys::next_address(profile);
        let mut tx = self.store.begin_write().await?;
        let current = tx.get(&key).await?.unwrap_or(0);
        let next = index.saturating_add(1);
        if next > current {
            tx.set(&key, &next)?;
            tx.commit().await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use alloy_primitives::{Bytes, U64, U256};
    use alloy_transport::mock::Asserter;
    use edw_network::test_support::mocked_provider;
    use edw_primitives::NetworkId;

    use super::*;

    #[tokio::test]
    async fn the_fresh_address_is_the_first_address_without_activity() {
        let instance = Instance::in_memory(NetworkId(1337)).await;
        let (_, profile) = instance.generate_profile(false, 0, None).await.unwrap();
        let mock = Asserter::new();
        mock.push_success(&U64::from(1)); // Address 0 has sent a transaction.
        mock.push_success(&U64::ZERO);
        mock.push_success(&Bytes::new());
        mock.push_success(&U256::ZERO);

        let fresh = instance
            .fresh_address(&profile, mocked_provider(&mock).as_ref())
            .await
            .unwrap();

        assert_eq!(fresh, instance.standard_address(&profile, 1).await.unwrap());
        assert!(mock.read_q().is_empty());
    }
}
