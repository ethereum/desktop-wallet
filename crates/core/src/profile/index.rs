use serde::{Deserialize, Serialize};

use super::record::ProfileRecord;

/// A profile index is a hardened BIP-32 child number, which must be below 2^31.
const MAX_PROFILE_INDEX: u32 = (1 << 31) - 1;

/// The instance's profiles.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ProfileIndex {
    profiles: Vec<ProfileRecord>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("profile name `{0}` is ambiguous")]
    Ambiguous(String),
    #[error("profile {mnemonic_index}/{profile_index} already exists")]
    Duplicate {
        mnemonic_index: u32,
        profile_index: u32,
    },
    #[error("profile name `{0}` is already used")]
    DuplicateName(String),
    #[error("profile index {0} is above the largest, {MAX_PROFILE_INDEX}")]
    IndexOutOfRange(u32),
    #[error("no profile matches `{0}`")]
    Unresolved(String),
}

impl ProfileIndex {
    #[must_use]
    pub fn list(&self) -> &[ProfileRecord] {
        &self.profiles
    }

    /// The profile `selector` names: `mnemonic/profile` first, then a unique name, then a
    /// unique display name.
    pub fn find(&self, selector: &str) -> Result<ProfileRecord, ProfileError> {
        let profiles = &self.profiles;
        let pair = selector
            .split_once('/')
            .and_then(|(left, right)| Some((left.parse().ok()?, right.parse().ok()?)));
        if let Some(record) =
            pair.and_then(|pair| profiles.iter().find(|profile| profile.key() == pair))
        {
            return Ok(record.clone());
        }

        let named: Vec<_> = profiles
            .iter()
            .filter(|profile| profile.name.as_deref() == Some(selector))
            .collect();
        match named.as_slice() {
            [record] => return Ok((*record).clone()),
            [] => {}
            _ => return Err(ProfileError::Ambiguous(selector.to_string())),
        }

        let displayed: Vec<_> = profiles
            .iter()
            .filter(|profile| profile.display_name() == selector)
            .collect();
        match displayed.as_slice() {
            [record] => Ok((*record).clone()),
            [] => Err(ProfileError::Unresolved(selector.to_string())),
            _ => Err(ProfileError::Ambiguous(selector.to_string())),
        }
    }

    /// Creates a profile on mnemonic `mnemonic_index`, at `profile_index` or else at the
    /// smallest unused one. Derives no keys.
    pub fn create(
        &mut self,
        mnemonic_index: u32,
        profile_index: Option<u32>,
        name: Option<String>,
    ) -> Result<ProfileRecord, ProfileError> {
        let profiles = &self.profiles;
        let profile_index = profile_index.unwrap_or_else(|| {
            let mut used: Vec<u32> = profiles
                .iter()
                .filter(|profile| profile.mnemonic_index == mnemonic_index)
                .map(|profile| profile.profile_index)
                .collect();
            used.sort_unstable();
            let mut next = 0;
            for index in used {
                if index == next {
                    next = next.saturating_add(1);
                } else if index > next {
                    break;
                }
            }
            next
        });
        if profiles
            .iter()
            .any(|profile| profile.key() == (mnemonic_index, profile_index))
        {
            return Err(ProfileError::Duplicate {
                mnemonic_index,
                profile_index,
            });
        }

        let record = ProfileRecord::new(mnemonic_index, profile_index, name);
        self.check_can_create(&record)?;
        self.profiles.push(record.clone());
        Ok(record)
    }

    /// Fails like [`Self::create`] would for `candidate`, without writing anything.
    fn check_can_create(&self, candidate: &ProfileRecord) -> Result<(), ProfileError> {
        check_index(candidate)?;
        candidate.check_unique_name(&self.profiles)
    }

    pub fn set_name(
        &mut self,
        mnemonic_index: u32,
        profile_index: u32,
        name: Option<String>,
    ) -> Result<ProfileRecord, ProfileError> {
        let Some(position) = self
            .profiles
            .iter()
            .position(|profile| profile.key() == (mnemonic_index, profile_index))
        else {
            return Err(ProfileError::Unresolved(format!(
                "{mnemonic_index}/{profile_index}"
            )));
        };
        let updated = ProfileRecord::new(mnemonic_index, profile_index, name);
        updated.check_unique_name(&self.profiles)?;
        self.profiles[position] = updated.clone();
        Ok(updated)
    }
}

fn check_index(record: &ProfileRecord) -> Result<(), ProfileError> {
    if record.profile_index > MAX_PROFILE_INDEX {
        return Err(ProfileError::IndexOutOfRange(record.profile_index));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_accepts_indices_only_below_2_pow_31() {
        let mut profiles = ProfileIndex::default();
        profiles.create(0, Some(MAX_PROFILE_INDEX), None).unwrap();

        let error = profiles
            .create(0, Some(MAX_PROFILE_INDEX + 1), Some("work".into()))
            .unwrap_err();
        assert!(
            matches!(error, ProfileError::IndexOutOfRange(index) if index == MAX_PROFILE_INDEX + 1)
        );
    }

    #[test]
    fn create_rejects_a_duplicate_pair_and_a_taken_display_name() {
        let mut profiles = ProfileIndex::default();
        profiles.create(0, Some(0), None).unwrap();

        let duplicate_pair = profiles
            .create(0, Some(0), Some("work".into()))
            .unwrap_err();
        assert!(matches!(
            duplicate_pair,
            ProfileError::Duplicate {
                mnemonic_index: 0,
                profile_index: 0
            }
        ));

        let duplicate_name = profiles.create(1, Some(0), None).unwrap_err();
        assert!(matches!(
            duplicate_name,
            ProfileError::DuplicateName(name) if name == "default"
        ));
    }

    #[test]
    fn set_name_rejects_a_taken_display_name() {
        let mut profiles = ProfileIndex::default();
        profiles.create(0, Some(0), Some("work".into())).unwrap();
        profiles.create(0, Some(1), Some("travel".into())).unwrap();

        let error = profiles.set_name(0, 1, Some("work".into())).unwrap_err();
        assert!(matches!(
            error,
            ProfileError::DuplicateName(name) if name == "work"
        ));
    }

    #[test]
    fn create_without_an_index_fills_the_first_hole_on_that_mnemonic() {
        let mut profiles = ProfileIndex::default();
        profiles.create(0, Some(0), None).unwrap();
        profiles.create(0, Some(3), Some("cold".into())).unwrap();

        assert_eq!(
            profiles
                .create(0, None, Some("a".into()))
                .unwrap()
                .profile_index,
            1
        );
        assert_eq!(
            profiles
                .create(1, None, Some("b".into()))
                .unwrap()
                .profile_index,
            0
        );
    }

    #[test]
    fn find_prefers_the_pair_then_the_name_then_the_display_name() {
        let mut profiles = ProfileIndex::default();
        profiles.create(0, Some(0), Some("work".into())).unwrap();
        profiles.create(0, Some(1), None).unwrap();

        assert_eq!(profiles.find("0/1").unwrap().key(), (0, 1));
        assert_eq!(profiles.find("work").unwrap().key(), (0, 0));
        assert_eq!(profiles.find("profile #1").unwrap().key(), (0, 1));
        assert!(matches!(
            profiles.find("nobody"),
            Err(ProfileError::Unresolved(_))
        ));
    }
}
