use std::sync::Arc;

use edw_executor::Executor;
use edw_executor_simple::SimpleExecutor;
use edw_network::NetworkEndpoint;
use edw_signer_private_key::PrivateKeySigner;

use super::{Instance, InstanceError};
use crate::{mnemonic::Mnemonic, profile::ProfileRecord, vault::DerivedAddress};

impl Instance {
    /// Builds the executor for the given `account` and network endpoint.
    pub async fn executor_for(
        &self,
        profile: &ProfileRecord,
        account: &DerivedAddress,
        endpoint: &Arc<dyn NetworkEndpoint>,
    ) -> Result<Box<dyn Executor>, InstanceError> {
        if let Some(external) = self.external_signer(profile).await? {
            // TODO: No external signers exist
            match external.signer {}
        }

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
    use zeroize::Zeroizing;

    use super::*;

    const FIXTURE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    #[tokio::test]
    async fn an_executor_runs_calls_as_the_account_it_is_for() {
        let instance = Instance::in_memory(NetworkId(1337)).await;
        let (_, profile) = instance
            .import_profile(Zeroizing::new(FIXTURE.to_string()), 2, None)
            .await
            .unwrap();
        let account = DerivedAddress {
            address: Mnemonic::parse(FIXTURE)
                .unwrap()
                .standard_address(3, 2)
                .unwrap(),
            index: 3,
        };
        let asserter = Asserter::new();
        asserter.push_success(&Bytes::from_static(&[1])); // The implementation is deployed.
        asserter.push_success(&U64::from(1337));

        let executor = instance
            .executor_for(&profile, &account, &mocked_provider(&asserter))
            .await
            .unwrap();

        assert_eq!(executor.address(), account.address);
    }
}
