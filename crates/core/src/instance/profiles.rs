use edw_signer::SignerSource;
use zeroize::Zeroizing;

use super::{Instance, InstanceError, keys};
use crate::{
    derived_address::DerivedAddress,
    keyring::{Keyring, RegisteredSigner},
    mnemonic::{Mnemonic, MnemonicRecord},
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
        self.seed_assets(&mut tx, &profile).await?;
        tx.commit().await?;
        Ok((mnemonic, profile))
    }

    /// Creates profile 0, paired with the external signer. If that fails, the signer is not stored.
    pub async fn import_external_profile(
        &self,
        signer: RegisteredSigner,
        name: Option<String>,
    ) -> Result<ProfileRecord, InstanceError> {
        let mut tx = self.store.begin_write().await?;
        let mut keyring: Keyring = tx.get(&keys::KEYRING).await?.unwrap_or_default();
        let mut profiles: ProfileIndex = tx.get(&keys::PROFILES).await?.unwrap_or_default();

        let signer = keyring.add_external_signer(signer)?;
        let profile = profiles.create(signer.index, Some(0), name)?;

        tx.set(&keys::KEYRING, &keyring)?;
        tx.set(&keys::PROFILES, &profiles)?;
        self.seed_assets(&mut tx, &profile).await?;
        tx.commit().await?;
        Ok(profile)
    }

    pub async fn check_external_profile_name(
        &self,
        name: Option<String>,
    ) -> Result<(), InstanceError> {
        let index = self.keyring().await?.next_index()?;
        ProfileRecord::new(index, 0, name).check_unique_name(&self.profiles().await?)?;
        Ok(())
    }

    pub async fn has_recovery_phrase(
        &self,
        profile: &ProfileRecord,
    ) -> Result<bool, InstanceError> {
        Ok(self
            .keyring()
            .await?
            .external_signer(profile.mnemonic_index)
            .is_none())
    }

    pub async fn signer_source(
        &self,
        profile: &ProfileRecord,
    ) -> Result<Box<dyn SignerSource>, InstanceError> {
        Ok(self
            .keyring()
            .await?
            .signer_source(profile.mnemonic_index)?)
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
        self.seed_assets(&mut tx, &profile).await?;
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

    pub async fn standard_address(
        &self,
        profile: &ProfileRecord,
        index: u32,
    ) -> Result<DerivedAddress, InstanceError> {
        let source = self.signer_source(profile).await?;
        Ok(DerivedAddress::derive(
            source.as_ref(),
            index,
            profile.profile_index,
        )?)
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
    use crate::{mnemonic::MnemonicError, profile::ProfileError, test_support::external_signer};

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
            DerivedAddress::new(
                alloy_primitives::address!("0x8D518dd6ebD188c590345C9409F00e47069F3E13"),
                2
            )
        );
    }

    #[tokio::test]
    async fn a_stored_signer_derives_the_addresses_of_its_seed() {
        let instance = instance().await;
        let profile = instance
            .import_external_profile(external_signer(FIXTURE, 0), None)
            .await
            .unwrap();

        let address = instance.standard_address(&profile, 1).await.unwrap();

        // `cast wallet address --mnemonic <FIXTURE> --mnemonic-index 1`
        assert_eq!(
            address,
            DerivedAddress::new(
                alloy_primitives::address!("0x6Fac4D18c912343BF86fa7049364Dd4E424Ab9C0"),
                1
            )
        );
    }

    #[tokio::test]
    async fn external_import_with_a_taken_name_stores_no_signer() {
        let instance = instance().await;
        instance.generate_profile(false, 0, None).await.unwrap();

        let error = instance
            .import_external_profile(external_signer(FIXTURE, 0), None)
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
