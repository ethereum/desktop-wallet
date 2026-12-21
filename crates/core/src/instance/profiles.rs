use alloy_primitives::Address;
use edw_network::NetworkEndpoint;
use zeroize::Zeroizing;

use super::{Instance, InstanceError, keys};
use crate::{
    asset::{self, Erc20Asset},
    external_signer::{ExternalSigner, ExternalSignerRecord},
    keyring::Keyring,
    mnemonic::{Mnemonic, MnemonicRecord, scan::EoaScan},
    profile::{ProfileIndex, ProfileRecord},
};

impl Instance {
    pub async fn profiles(&self) -> Result<Vec<ProfileRecord>, InstanceError> {
        Ok(self.profile_index().await?.list().to_vec())
    }

    /// The profile `selector` names, as `mnemonic/profile` or a unique name.
    pub async fn profile(&self, selector: &str) -> Result<ProfileRecord, InstanceError> {
        Ok(self.profile_index().await?.find(selector)?)
    }

    /// The ERC-20s `profile` reads: the network's defaults, minus opt-outs, then its opt-ins.
    pub async fn profile_erc20s(
        &self,
        profile: &ProfileRecord,
    ) -> Result<Vec<Erc20Asset>, InstanceError> {
        let mut tx = self.store.begin_read().await?;
        let registered = tx.get(&keys::ERC20S).await?.unwrap_or_default();
        let assets = tx
            .get(&keys::profile_assets(profile))
            .await?
            .unwrap_or_default();
        Ok(asset::profile_erc20s(
            &registered,
            &assets,
            self.network.id,
        )?)
    }

    /// Opts `profile` into the ERC-20 at `address`, clearing an opt-out when `address` is a default.
    pub async fn opt_in_erc20(
        &self,
        profile: &ProfileRecord,
        endpoint: &dyn NetworkEndpoint,
        address: Address,
    ) -> Result<Erc20Asset, InstanceError> {
        let registered = self
            .store
            .begin_read()
            .await?
            .get(&keys::ERC20S)
            .await?
            .unwrap_or_default();
        let asset = asset::lookup_erc20(&registered, endpoint, self.network.id, address).await?;

        let assets_key = keys::profile_assets(profile);
        let mut tx = self.store.begin_write().await?;
        let mut registered = tx.get(&keys::ERC20S).await?.unwrap_or_default();
        let mut assets = tx.get(&assets_key).await?.unwrap_or_default();
        asset::opt_in(&mut registered, &mut assets, self.network.id, asset.clone());
        tx.set(&keys::ERC20S, &registered)?;
        tx.set(&assets_key, &assets)?;
        tx.commit().await?;
        Ok(asset)
    }

    /// Stops `profile` tracking the ERC-20 at `address`.
    ///
    /// A default is recorded in `opted_out`. Any other tracked token is removed from `opted_in`.
    pub async fn opt_out_erc20(
        &self,
        profile: &ProfileRecord,
        address: Address,
    ) -> Result<Erc20Asset, InstanceError> {
        let assets_key = keys::profile_assets(profile);
        let mut tx = self.store.begin_write().await?;
        let registered = tx.get(&keys::ERC20S).await?.unwrap_or_default();
        let mut assets = tx.get(&assets_key).await?.unwrap_or_default();
        let asset = asset::opt_out(&registered, &mut assets, self.network.id, address)?;
        tx.set(&assets_key, &assets)?;
        tx.commit().await?;
        Ok(asset)
    }

    /// The recovery phrase `profile` derives from.
    pub async fn recovery_phrase(
        &self,
        profile: &ProfileRecord,
    ) -> Result<Zeroizing<String>, InstanceError> {
        let keyring = self.keyring().await?;
        let record = keyring.mnemonic(profile.mnemonic_index)?;
        Ok(Zeroizing::new(record.phrase.clone()))
    }

    /// Generates a recovery phrase and creates exactly one profile on it, at `profile_index`.
    pub async fn generate_profile(
        &self,
        long_phrase: bool,
        profile_index: u32,
        name: Option<String>,
    ) -> Result<(MnemonicRecord, ProfileRecord), InstanceError> {
        let mnemonic = Mnemonic::generate(long_phrase)?;
        self.import_profile(mnemonic.phrase(), profile_index, name)
            .await
    }

    /// Stores `phrase` and creates exactly one profile on it, at `profile_index`.
    ///
    /// Checks the phrase, then the profile name and index, so a profile that cannot be created
    /// stores no phrase.
    pub async fn import_profile(
        &self,
        phrase: Zeroizing<String>,
        profile_index: u32,
        name: Option<String>,
    ) -> Result<(MnemonicRecord, ProfileRecord), InstanceError> {
        let mut tx = self.store.begin_write().await?;
        let mut keyring: Keyring = tx.get(&keys::KEYRING).await?.unwrap_or_default();
        let mut profiles: ProfileIndex = tx.get(&keys::PROFILES).await?.unwrap_or_default();

        let mnemonic = keyring.add_mnemonic(&phrase)?;
        let profile = profiles.create(mnemonic.index, Some(profile_index), name)?;

        tx.set(&keys::KEYRING, &keyring)?;
        tx.set(&keys::PROFILES, &profiles)?;
        tx.commit().await?;
        Ok((mnemonic, profile))
    }

    /// Stores `signer` and creates exactly one profile on it, at `profile_index`.
    ///
    /// Checks the signer, then the profile name and index, so a profile that cannot be created
    /// stores no signer.
    pub async fn import_external_profile(
        &self,
        signer: ExternalSigner,
        profile_index: u32,
        name: Option<String>,
    ) -> Result<(ExternalSignerRecord, ProfileRecord), InstanceError> {
        let mut tx = self.store.begin_write().await?;
        let mut keyring: Keyring = tx.get(&keys::KEYRING).await?.unwrap_or_default();
        let mut profiles: ProfileIndex = tx.get(&keys::PROFILES).await?.unwrap_or_default();

        let signer = keyring.add_external_signer(signer)?;
        let profile = profiles.create(signer.index, Some(profile_index), name)?;

        tx.set(&keys::KEYRING, &keyring)?;
        tx.set(&keys::PROFILES, &profiles)?;
        tx.commit().await?;
        Ok((signer, profile))
    }

    /// The external signer `profile` is on, or `None` when it is on a recovery phrase.
    pub async fn external_signer(
        &self,
        profile: &ProfileRecord,
    ) -> Result<Option<ExternalSignerRecord>, InstanceError> {
        Ok(self
            .keyring()
            .await?
            .external_signer(profile.mnemonic_index)
            .cloned())
    }

    /// Creates a profile on stored mnemonic `mnemonic_index`, at `profile_index` or else at
    /// the smallest unused index.
    pub async fn add_profile(
        &self,
        mnemonic_index: u32,
        profile_index: Option<u32>,
        name: Option<String>,
    ) -> Result<ProfileRecord, InstanceError> {
        let mut tx = self.store.begin_write().await?;
        let keyring: Keyring = tx.get(&keys::KEYRING).await?.unwrap_or_default();
        keyring.mnemonic(mnemonic_index)?;
        let mut profiles: ProfileIndex = tx.get(&keys::PROFILES).await?.unwrap_or_default();
        let profile = profiles.create(mnemonic_index, profile_index, name)?;
        tx.set(&keys::PROFILES, &profiles)?;
        tx.commit().await?;
        Ok(profile)
    }

    pub async fn set_profile_name(
        &self,
        mnemonic_index: u32,
        profile_index: u32,
        name: Option<String>,
    ) -> Result<ProfileRecord, InstanceError> {
        let mut tx = self.store.begin_write().await?;
        let mut profiles: ProfileIndex = tx.get(&keys::PROFILES).await?.unwrap_or_default();
        let profile = profiles.set_name(mnemonic_index, profile_index, name)?;
        tx.set(&keys::PROFILES, &profiles)?;
        tx.commit().await?;
        Ok(profile)
    }

    /// Scans `profile`'s standard EOAs on `endpoint` for on-chain use.
    pub async fn scan_profile(
        &self,
        profile: &ProfileRecord,
        endpoint: &dyn NetworkEndpoint,
    ) -> Result<EoaScan, InstanceError> {
        Ok(self
            .mnemonic(profile)
            .await?
            .scan_standard_eoas(profile.profile_index, endpoint)
            .await?)
    }

    /// `profile`'s standard address at `m/44'/60'/x'/0/index`, derived from its recovery phrase.
    ///
    /// # Errors
    /// Returns [`crate::mnemonic::MnemonicError::NotAPhrase`] for a profile on an external signer.
    pub async fn standard_address(
        &self,
        profile: &ProfileRecord,
        index: u32,
    ) -> Result<Address, InstanceError> {
        Ok(self
            .mnemonic(profile)
            .await?
            .standard_address(index, profile.profile_index)?)
    }

    async fn mnemonic(&self, profile: &ProfileRecord) -> Result<Mnemonic, InstanceError> {
        Ok(self
            .keyring()
            .await?
            .mnemonic(profile.mnemonic_index)?
            .mnemonic()?)
    }

    async fn keyring(&self) -> Result<Keyring, InstanceError> {
        let mut tx = self.store.begin_read().await?;
        Ok(tx.get(&keys::KEYRING).await?.unwrap_or_default())
    }

    async fn profile_index(&self) -> Result<ProfileIndex, InstanceError> {
        let mut tx = self.store.begin_read().await?;
        Ok(tx.get(&keys::PROFILES).await?.unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use edw_primitives::NetworkId;

    use super::*;
    use crate::{mnemonic::MnemonicError, profile::ProfileError};

    const FIXTURE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    const SECOND_FIXTURE: &str =
        "legal winner thank year wave sausage worth useful legal winner thank yellow";

    async fn instance() -> Instance {
        Instance::in_memory(NetworkId(1337)).await
    }

    #[tokio::test]
    async fn new_on_an_empty_instance_is_mnemonic_0_and_profile_0() {
        let instance = instance().await;
        let (mnemonic, profile) = instance.generate_profile(false, 0, None).await.unwrap();

        assert_eq!(mnemonic.index, 0);
        assert_eq!(mnemonic.phrase.split_whitespace().count(), 12);
        assert_eq!(profile.key(), (0, 0));
    }

    #[tokio::test]
    async fn import_creates_only_the_requested_index() {
        let instance = instance().await;
        instance.generate_profile(false, 0, None).await.unwrap();

        let (mnemonic, profile) = instance
            .import_profile(
                Zeroizing::new(SECOND_FIXTURE.to_string()),
                3,
                Some("work".into()),
            )
            .await
            .unwrap();

        assert_eq!((mnemonic.index, profile.key()), (1, (1, 3)));
        let on_second: Vec<u32> = instance
            .profiles()
            .await
            .unwrap()
            .iter()
            .filter(|profile| profile.mnemonic_index == 1)
            .map(|profile| profile.profile_index)
            .collect();
        assert_eq!(on_second, vec![3]);
    }

    #[tokio::test]
    async fn import_rejects_a_stored_phrase() {
        let instance = instance().await;
        instance
            .import_profile(Zeroizing::new(FIXTURE.to_string()), 0, None)
            .await
            .unwrap();

        let error = instance
            .import_profile(Zeroizing::new(FIXTURE.to_string()), 1, Some("work".into()))
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            InstanceError::Mnemonic(MnemonicError::DuplicatePhrase { index: 0 })
        ));
    }

    #[tokio::test]
    async fn import_with_a_taken_name_stores_no_phrase() {
        let instance = instance().await;
        instance.generate_profile(false, 0, None).await.unwrap();

        let error = instance
            .import_profile(Zeroizing::new(SECOND_FIXTURE.to_string()), 0, None)
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            InstanceError::Profile(ProfileError::DuplicateName(_))
        ));
        assert!(matches!(
            instance.add_profile(1, None, Some("probe".into())).await,
            Err(InstanceError::Mnemonic(MnemonicError::Unresolved(1)))
        ));
    }

    #[tokio::test]
    async fn external_import_with_a_taken_name_stores_no_signer() {
        let instance = instance().await;
        instance.generate_profile(false, 0, None).await.unwrap();

        let error = instance
            .import_external_profile(
                ExternalSigner::Ledger {
                    identity: Address::repeat_byte(1),
                },
                0,
                None,
            )
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            InstanceError::Profile(ProfileError::DuplicateName(_))
        ));
        assert!(matches!(
            instance.add_profile(1, None, Some("probe".into())).await,
            Err(InstanceError::Mnemonic(MnemonicError::Unresolved(1)))
        ));
    }

    #[tokio::test]
    async fn import_with_an_index_out_of_range_stores_no_phrase() {
        let instance = instance().await;

        let error = instance
            .import_profile(Zeroizing::new(FIXTURE.to_string()), 1 << 31, None)
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            InstanceError::Profile(ProfileError::IndexOutOfRange(_))
        ));
        assert!(matches!(
            instance.add_profile(0, None, None).await,
            Err(InstanceError::Mnemonic(MnemonicError::Unresolved(0)))
        ));
    }

    #[tokio::test]
    async fn recovery_phrase_is_the_profiles_own() {
        let instance = instance().await;
        instance
            .import_profile(Zeroizing::new(FIXTURE.to_string()), 0, None)
            .await
            .unwrap();
        let (_, second) = instance
            .import_profile(
                Zeroizing::new(SECOND_FIXTURE.to_string()),
                0,
                Some("work".into()),
            )
            .await
            .unwrap();

        let phrase = instance.recovery_phrase(&second).await.unwrap();

        assert_eq!(phrase.as_str(), SECOND_FIXTURE);
    }

    #[tokio::test]
    async fn standard_address_derives_from_the_profiles_phrase_and_index() {
        let instance = instance().await;
        instance
            .import_profile(Zeroizing::new(FIXTURE.to_string()), 0, None)
            .await
            .unwrap();
        let (_, second) = instance
            .import_profile(
                Zeroizing::new(SECOND_FIXTURE.to_string()),
                1,
                Some("work".into()),
            )
            .await
            .unwrap();

        let address = instance.standard_address(&second, 2).await.unwrap();

        // `m/44'/60'/1'/0/2` of `SECOND_FIXTURE`.
        assert_eq!(
            address,
            alloy_primitives::address!("0x8D518dd6ebD188c590345C9409F00e47069F3E13")
        );
    }

    #[tokio::test]
    async fn profile_records_never_hold_the_phrase() {
        let instance = instance().await;
        instance
            .import_profile(Zeroizing::new(FIXTURE.to_string()), 0, None)
            .await
            .unwrap();

        let encoded = postcard::to_stdvec(&instance.profiles().await.unwrap()).unwrap();
        assert!(
            !encoded
                .windows(FIXTURE.len())
                .any(|window| window == FIXTURE.as_bytes())
        );
    }
}
