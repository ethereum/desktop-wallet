use std::sync::Arc;

use alloy_primitives::Address;
use edw_network::NetworkEndpoint;
use edw_store::WriteTx;
use futures::future::join_all;

use super::{Instance, InstanceError, keys};
use crate::{
    mnemonic::scan::EoaScan,
    profile::ProfileRecord,
    vault::{
        Vault, VaultRecord,
        address::{ADDRESS_VAULT_TAG, AddressVault, DerivedAddress},
    },
};

impl Instance {
    /// The vaults `profile` holds, in the order they were added.
    pub async fn vault_records(
        &self,
        profile: &ProfileRecord,
    ) -> Result<Vec<VaultRecord>, InstanceError> {
        let mut tx = self.store.begin_read().await?;
        Ok(tx.get(&keys::vaults(profile)).await?.unwrap_or_default())
    }

    /// Public addresses already stored for this profile, ordered by derivation index.
    pub async fn stored_address_accounts(
        &self,
        profile: &ProfileRecord,
    ) -> Result<Vec<DerivedAddress>, InstanceError> {
        let mut tx = self.store.begin_read().await?;
        let records = tx.get(&keys::vaults(profile)).await?.unwrap_or_default();
        let mut addresses = Vec::new();
        for record in records
            .iter()
            .filter(|record| record.tag == ADDRESS_VAULT_TAG)
        {
            let derived = tx.get(&keys::derived_address(record)).await?;
            addresses.push(derived.ok_or(InstanceError::MissingAddress(record.id))?);
        }
        addresses.sort_by_key(|address| address.index);
        addresses.dedup_by_key(|address| address.index);
        Ok(addresses)
    }

    /// Lists `record` among `profile`'s vaults.
    pub async fn add_vault(
        &self,
        profile: &ProfileRecord,
        record: VaultRecord,
    ) -> Result<(), InstanceError> {
        let key = keys::vaults(profile);
        let mut tx = self.store.begin_write().await?;
        let mut records = tx.get(&key).await?.unwrap_or_default();
        records.push(record);
        tx.set(&key, &records)?;
        tx.commit().await?;
        Ok(())
    }

    /// Adds an address vault for each address in `scan`, or else for `first`.
    ///
    /// `first` is `profile`'s address 0, used when `scan` found none or is `None`. Skips each
    /// index `profile` already has an address vault for, and returns the addresses it added.
    pub async fn add_scanned_address_vaults(
        &self,
        profile: &ProfileRecord,
        scan: Option<&EoaScan>,
        first: Address,
    ) -> Result<Vec<(u32, Address)>, InstanceError> {
        let addresses = match scan {
            Some(scan) if !scan.addresses.is_empty() => scan.addresses.clone(),
            _ => vec![(0, first)],
        };
        self.add_address_vaults(profile, addresses).await
    }

    /// Adds an address vault to `profile` for its standard address `index`, unless it has one.
    ///
    /// # Errors
    /// Returns an error when the profile's vault records cannot be read or written.
    pub async fn add_address_vault(
        &self,
        profile: &ProfileRecord,
        index: u32,
        address: Address,
    ) -> Result<(), InstanceError> {
        self.add_address_vaults(profile, vec![(index, address)])
            .await?;
        Ok(())
    }

    /// Builds each of `records` against `endpoint`, concurrently and in order. A vault that fails
    /// to build keeps its error, and does not stop the others.
    pub async fn build_vaults(
        &self,
        records: &[VaultRecord],
        endpoint: &Arc<dyn NetworkEndpoint>,
    ) -> Vec<Result<Box<dyn Vault>, InstanceError>> {
        join_all(
            records
                .iter()
                .map(|record| self.build_vault(record, endpoint)),
        )
        .await
    }

    /// Constructs the vault `record` names. Every kind of vault the wallet supports is listed here.
    async fn build_vault(
        &self,
        record: &VaultRecord,
        endpoint: &Arc<dyn NetworkEndpoint>,
    ) -> Result<Box<dyn Vault>, InstanceError> {
        match record.tag.as_str() {
            ADDRESS_VAULT_TAG => {
                let mut tx = self.store.begin_read().await?;
                let derived = tx
                    .get(&keys::derived_address(record))
                    .await?
                    .ok_or(InstanceError::MissingAddress(record.id))?;
                Ok(Box::new(AddressVault::new(
                    derived.address,
                    endpoint.clone(),
                )))
            }
            tag => Err(InstanceError::UnknownVaultTag(tag.to_string())),
        }
    }

    async fn add_address_vaults(
        &self,
        profile: &ProfileRecord,
        addresses: Vec<(u32, Address)>,
    ) -> Result<Vec<(u32, Address)>, InstanceError> {
        let key = keys::vaults(profile);
        let mut tx = self.store.begin_write().await?;
        let mut records = tx.get(&key).await?.unwrap_or_default();
        let stored = stored_indices(&mut tx, &records).await?;
        let missing: Vec<(u32, Address)> = addresses
            .into_iter()
            .filter(|(index, _)| !stored.contains(index))
            .collect();

        for &(index, address) in &missing {
            let record = VaultRecord::new(ADDRESS_VAULT_TAG);
            tx.set(
                &keys::derived_address(&record),
                &DerivedAddress { address, index },
            )?;
            records.push(record);
        }
        tx.set(&key, &records)?;
        tx.commit().await?;
        Ok(missing)
    }
}

async fn stored_indices(
    tx: &mut WriteTx<'_>,
    records: &[VaultRecord],
) -> Result<Vec<u32>, InstanceError> {
    let mut indices = Vec::new();
    for record in records
        .iter()
        .filter(|record| record.tag == ADDRESS_VAULT_TAG)
    {
        let derived = tx
            .get(&keys::derived_address(record))
            .await?
            .ok_or(InstanceError::MissingAddress(record.id))?;
        indices.push(derived.index);
    }
    Ok(indices)
}

#[cfg(test)]
mod tests {
    use alloy_primitives::Address;
    use alloy_transport::mock::Asserter;
    use edw_network::test_support::mocked_provider;
    use edw_primitives::NetworkId;
    use zeroize::Zeroizing;

    use super::*;

    const FIXTURE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    async fn instance() -> Instance {
        Instance::in_memory(NetworkId(1337)).await
    }

    fn profile(profile_index: u32) -> ProfileRecord {
        ProfileRecord::new(0, profile_index, None)
    }

    async fn imported(instance: &Instance) -> ProfileRecord {
        let (_, profile) = instance
            .import_profile(Zeroizing::new(FIXTURE.to_string()), 0, None)
            .await
            .unwrap();
        profile
    }

    async fn derived_addresses(
        instance: &Instance,
        profile: &ProfileRecord,
    ) -> Vec<(u32, Address)> {
        instance
            .stored_address_accounts(profile)
            .await
            .unwrap()
            .into_iter()
            .map(|derived| (derived.index, derived.address))
            .collect()
    }

    #[tokio::test]
    async fn added_vaults_are_listed_in_order() {
        let instance = instance().await;
        let (first, second) = (VaultRecord::new("a"), VaultRecord::new("b"));
        instance
            .add_vault(&profile(0), first.clone())
            .await
            .unwrap();
        instance
            .add_vault(&profile(0), second.clone())
            .await
            .unwrap();
        assert_eq!(
            instance.vault_records(&profile(0)).await.unwrap(),
            [first, second]
        );
    }

    #[tokio::test]
    async fn a_vault_is_listed_only_for_its_profile() {
        let instance = instance().await;
        instance
            .add_vault(&profile(0), VaultRecord::new("a"))
            .await
            .unwrap();
        assert!(
            instance
                .vault_records(&profile(1))
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn an_unknown_tag_fails_only_its_own_vault() {
        let instance = instance().await;
        instance
            .add_vault(&profile(0), VaultRecord::new("no-such-vault"))
            .await
            .unwrap();
        instance
            .add_address_vault(&profile(0), 1, Address::repeat_byte(1))
            .await
            .unwrap();
        let records = instance.vault_records(&profile(0)).await.unwrap();
        let endpoint = mocked_provider(&Asserter::new());

        let built = instance.build_vaults(&records, &endpoint).await;

        assert!(built[0].is_err());
        assert!(built[1].is_ok());
    }

    #[tokio::test]
    async fn each_address_in_a_scan_becomes_a_vault() {
        let instance = instance().await;
        let profile = imported(&instance).await;
        let used = vec![
            (3, Address::repeat_byte(0xaa)),
            (15, Address::repeat_byte(0xbb)),
        ];
        let scan = EoaScan {
            addresses: used.clone(),
            last_used: Some(15),
            next_unused: 16,
        };

        instance
            .add_scanned_address_vaults(&profile, Some(&scan), Address::repeat_byte(0xa0))
            .await
            .unwrap();

        assert_eq!(derived_addresses(&instance, &profile).await, used);
    }

    #[tokio::test]
    async fn an_index_already_stored_is_not_added_again() {
        let instance = instance().await;
        let address = Address::repeat_byte;
        instance
            .add_address_vault(&profile(0), 0, address(0xa0))
            .await
            .unwrap();
        let scan = EoaScan {
            addresses: vec![(0, address(0xa0)), (1, address(0xa1))],
            last_used: Some(1),
            next_unused: 2,
        };

        let added = instance
            .add_scanned_address_vaults(&profile(0), Some(&scan), address(0xa0))
            .await
            .unwrap();

        assert_eq!(added, [(1, address(0xa1))]);
    }

    #[tokio::test]
    async fn an_address_registered_twice_is_one_vault() {
        let instance = instance().await;
        let address = Address::repeat_byte(0xa7);
        for _ in 0..2 {
            instance
                .add_address_vault(&profile(0), 7, address)
                .await
                .unwrap();
        }
        assert_eq!(
            derived_addresses(&instance, &profile(0)).await,
            [(7, address)]
        );
    }

    #[tokio::test]
    async fn vaults_of_other_kinds_are_not_read_as_addresses() {
        let instance = instance().await;
        instance
            .add_vault(&profile(0), VaultRecord::new("other"))
            .await
            .unwrap();
        let first = Address::repeat_byte(0xa0);

        let added = instance
            .add_scanned_address_vaults(&profile(0), None, first)
            .await
            .unwrap();

        assert_eq!(added, [(0, first)]);
    }

    #[tokio::test]
    async fn without_a_used_address_address_0_is_added() {
        let no_used = EoaScan {
            addresses: Vec::new(),
            last_used: None,
            next_unused: 0,
        };
        let first = Address::repeat_byte(0xa0);
        for scan in [Some(&no_used), None] {
            let instance = instance().await;

            instance
                .add_scanned_address_vaults(&profile(0), scan, first)
                .await
                .unwrap();

            assert_eq!(
                derived_addresses(&instance, &profile(0)).await,
                [(0, first)]
            );
        }
    }
}
