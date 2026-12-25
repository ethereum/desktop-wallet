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
