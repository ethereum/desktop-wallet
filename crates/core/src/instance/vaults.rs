use std::sync::Arc;

use edw_network::NetworkEndpoint;
use edw_vault_address::AddressVault;
use edw_vault_stealth::{StealthScan, StealthVault};
use kohaku_stealth::scheme3::Account;

use super::{Instance, InstanceError, keys};
use crate::{
    mnemonic::{Mnemonic, MnemonicError, scan::scan_standard_eoas},
    profile::ProfileRecord,
    stealth::deployment,
    vault::{AddressVaultRecord, ProfileVault, StealthVaultRecord},
};

impl Instance {
    /// Returns all vaults for the given `profile`.
    pub async fn vaults(
        &self,
        profile: &ProfileRecord,
    ) -> Result<Vec<ProfileVault>, InstanceError> {
        let av = self.address_vaults(profile).await?;
        let mut vaults: Vec<ProfileVault> = av.into_iter().map(ProfileVault::from).collect();

        if let Some(sv) = self.stealth_vault(profile).await? {
            vaults.push(sv.into());
        }

        Ok(vaults)
    }

    /// Returns all address vaults for the given `profile`.
    pub async fn address_vaults(
        &self,
        profile: &ProfileRecord,
    ) -> Result<Vec<AddressVault>, InstanceError> {
        let endpoint = self.rpc().await?;
        let avr = self.address_vault_records(profile).await?;
        let av = avr
            .iter()
            .map(|record| AddressVault::new(record.inner.address(), endpoint.clone()))
            .collect();
        Ok(av)
    }

    /// Returns the stealth vault for the given `profile` if it exists.
    pub async fn stealth_vault(
        &self,
        profile: &ProfileRecord,
    ) -> Result<Option<StealthVault>, InstanceError> {
        let endpoint = self.rpc().await?;
        let svr = self.stealth_vault_record(profile).await?;
        self.build_stealth_vault(profile, svr, endpoint).await
    }

    /// Scans `profile`'s addresses and returns a list of proposed address vaults.
    ///
    /// Returns vaults for addresses that are used on-chain and not already stored.
    pub async fn scan_address_vaults(
        &self,
        profile: &ProfileRecord,
    ) -> Result<Vec<AddressVaultRecord>, InstanceError> {
        let endpoint = self.rpc().await?;
        let source = self.signer_source(profile).await?;
        let scanned =
            scan_standard_eoas(source.as_ref(), profile.profile_index, endpoint.as_ref()).await?;

        let stored = self.address_vault_records(profile).await?;
        Ok(scanned
            .into_iter()
            .map(|inner| AddressVaultRecord { inner })
            .filter(|vault| !has_index(&stored, vault.inner.index()))
            .collect())
    }

    /// Adds an address vault for the given `profile` unless it already has one at that index.
    ///
    /// Returns whether it was added.
    pub async fn add_address_vault(
        &self,
        profile: &ProfileRecord,
        vault: AddressVaultRecord,
    ) -> Result<bool, InstanceError> {
        let added = self.add_address_vaults(profile, vec![vault]).await?;
        Ok(!added.is_empty())
    }

    /// Adds `vaults` to the given `profile`, skipping each index it already has a vault for.
    ///
    /// Returns the added vaults.
    pub async fn add_address_vaults(
        &self,
        profile: &ProfileRecord,
        vaults: Vec<AddressVaultRecord>,
    ) -> Result<Vec<AddressVaultRecord>, InstanceError> {
        let key = keys::address_vaults(profile);
        let mut tx = self.store.begin_write().await?;
        let mut records = tx.get(&key).await?.unwrap_or_default();
        let mut added = Vec::new();
        for vault in vaults {
            if has_index(&records, vault.inner.index()) {
                continue;
            }
            records.push(vault.clone());
            added.push(vault);
        }

        tx.set(&key, &records)?;
        tx.commit().await?;
        Ok(added)
    }

    /// Sets the stealth vault for the given `profile`.
    pub async fn set_stealth_vault(
        &self,
        profile: &ProfileRecord,
        vault: StealthVaultRecord,
    ) -> Result<(), InstanceError> {
        let mut tx = self.store.begin_write().await?;
        tx.set(&keys::stealth_vault(profile), &vault)?;
        tx.commit().await?;
        Ok(())
    }

    /// Runs a sync batch for the stealth vault of the given `profile`.
    ///
    /// Saves the updated stealth vault record after scanning.
    pub async fn sync_stealth_batch(
        &self,
        profile: &ProfileRecord,
        vault: &mut StealthVault,
    ) -> Result<(), InstanceError> {
        vault.scan_next_batch().await?;
        let record = StealthVaultRecord {
            inner: vault.scan().clone(),
        };
        self.set_stealth_vault(profile, record).await
    }

    /// Returns all address vault records for the given `profile`.
    pub async fn address_vault_records(
        &self,
        profile: &ProfileRecord,
    ) -> Result<Vec<AddressVaultRecord>, InstanceError> {
        let mut tx = self.store.begin_read().await?;
        let v = tx
            .get(&keys::address_vaults(profile))
            .await?
            .unwrap_or_default();

        Ok(v)
    }

    async fn stealth_vault_record(
        &self,
        profile: &ProfileRecord,
    ) -> Result<Option<StealthVaultRecord>, InstanceError> {
        let mut tx = self.store.begin_read().await?;
        let v = tx.get(&keys::stealth_vault(profile)).await?;

        Ok(v)
    }

    /// If `record` is None, creates a new stealth vault for the chain's stealth contract deployment.
    async fn build_stealth_vault(
        &self,
        profile: &ProfileRecord,
        record: Option<StealthVaultRecord>,
        endpoint: Arc<dyn NetworkEndpoint>,
    ) -> Result<Option<StealthVault>, InstanceError> {
        let Some(deployment) = deployment(&self.network) else {
            return Ok(None);
        };
        if !self.has_recovery_phrase(profile).await? {
            return Ok(None);
        }
        let recovery_phrase = self.recovery_phrase(profile).await?;
        let mnemonic = Mnemonic::parse(&recovery_phrase)?;
        let secret = mnemonic.stealth_secret_scheme_3(profile.profile_index)?;
        let account = Account::from_secret(&secret).map_err(MnemonicError::from)?;
        let scan = record.map_or_else(
            || StealthScan::new(deployment.deployed_block),
            |record| record.inner,
        );
        Ok(Some(StealthVault::new(account, deployment, endpoint, scan)))
    }
}

fn has_index(records: &[AddressVaultRecord], index: u32) -> bool {
    records.iter().any(|record| record.inner.index() == index)
}

#[cfg(test)]
mod tests {
    use alloy_primitives::Address;
    use alloy_transport::mock::Asserter;
    use edw_network::test_support::mocked_provider;
    use edw_primitives::NetworkId;

    use super::*;
    use crate::{derived_address::DerivedAddress, test_support::external_signer};

    fn record(index: u8) -> AddressVaultRecord {
        AddressVaultRecord {
            inner: DerivedAddress::new(Address::repeat_byte(index), index.into()),
        }
    }

    #[tokio::test]
    async fn add_address_vault_prevents_duplicates() {
        let instance = Instance::in_memory(NetworkId(1337)).await;
        let profile = ProfileRecord::new(0, 0, None);

        assert!(
            instance
                .add_address_vault(&profile, record(0))
                .await
                .unwrap()
        );
        assert!(
            !instance
                .add_address_vault(&profile, record(0))
                .await
                .unwrap()
        );
        assert!(
            instance
                .add_address_vault(&profile, record(1))
                .await
                .unwrap()
        );

        let stored = instance.address_vault_records(&profile).await.unwrap();
        assert_eq!(stored, [record(0), record(1)]);
    }

    #[tokio::test]
    async fn add_address_vaults_adds_each_vault() {
        let instance = Instance::in_memory(NetworkId(1337)).await;
        let profile = ProfileRecord::new(0, 0, None);
        let vaults = vec![record(0), record(1)];

        let added = instance
            .add_address_vaults(&profile, vaults.clone())
            .await
            .unwrap();

        assert_eq!(added, vaults);
        let stored = instance.address_vault_records(&profile).await.unwrap();
        assert_eq!(stored, vaults);
    }

    #[tokio::test]
    async fn an_external_profile_has_no_stealth_vault() {
        let instance = Instance::in_memory(NetworkId(1))
            .await
            .with_endpoint(mocked_provider(&Asserter::new()));
        let source = external_signer(
            "legal winner thank year wave sausage worth useful legal winner thank yellow",
            0,
        );
        let profile = instance
            .import_external_profile(source, None)
            .await
            .unwrap();

        assert!(instance.stealth_vault(&profile).await.unwrap().is_none());
    }
}
