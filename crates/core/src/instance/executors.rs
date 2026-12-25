use std::sync::Arc;

use edw_executor::Executor;
use edw_executor_simple::SimpleExecutor;
use edw_signer_private_key::PrivateKeySigner;

use super::{Instance, InstanceError};
use crate::{mnemonic::Mnemonic, profile::ProfileRecord, vault::DerivedAddress};

impl Instance {
    /// Builds the executor for the given `account` and network endpoint.
    pub async fn executor_for(
        &self,
        profile: &ProfileRecord,
        account: &DerivedAddress,
    ) -> Result<Box<dyn Executor>, InstanceError> {
        let endpoint = self.rpc().await?;
        let phrase = self.recovery_phrase(profile).await?;
        let key = Mnemonic::parse(phrase.as_str())?
            .standard_address_key(account.index, profile.profile_index)?;
        let signer = Arc::new(PrivateKeySigner::from_signing_key(key));

        Ok(Box::new(
            SimpleExecutor::new(signer, endpoint.clone()).await?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use alloy_primitives::{Bytes, U64};
    use alloy_transport::mock::Asserter;
    use edw_network::test_support::mocked_provider;
    use edw_primitives::NetworkId;

    use super::*;

    #[tokio::test]
    async fn executor_for_returns_an_executor_for_the_account() {
        let asserter = Asserter::new();
        asserter.push_success(&Bytes::from_static(&[1])); // The implementation is deployed.
        asserter.push_success(&U64::from(1337));
        let instance = Instance::in_memory(NetworkId(1337))
            .await
            .with_endpoint(mocked_provider(&asserter));
        let (_, profile) = instance.generate_profile(false, 2, None).await.unwrap();
        let account = DerivedAddress {
            address: instance.standard_address(&profile, 3).await.unwrap(),
            index: 3,
        };

        let executor = instance.executor_for(&profile, &account).await.unwrap();

        assert_eq!(executor.address(), account.address);
    }
}
