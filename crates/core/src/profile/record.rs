use serde::{Deserialize, Serialize};

use super::index::ProfileError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileRecord {
    pub mnemonic_index: u32,
    pub profile_index: u32,
    pub name: Option<String>,
}

impl ProfileRecord {
    /// Treats an empty name or `-` as no name.
    #[must_use]
    pub fn new(mnemonic_index: u32, profile_index: u32, name: Option<String>) -> Self {
        Self {
            mnemonic_index,
            profile_index,
            name: name.filter(|name| !name.is_empty() && name != "-"),
        }
    }

    /// `(mnemonic_index, profile_index)`, which identifies the profile.
    #[must_use]
    pub const fn key(&self) -> (u32, u32) {
        (self.mnemonic_index, self.profile_index)
    }

    /// Rejects `self` if another profile in `profiles` has the same display name.
    pub fn check_unique_name(&self, profiles: &[Self]) -> Result<(), ProfileError> {
        let display = self.display_name();
        let taken = profiles
            .iter()
            .any(|profile| profile.key() != self.key() && profile.display_name() == display);
        if taken {
            Err(ProfileError::DuplicateName(display))
        } else {
            Ok(())
        }
    }

    #[must_use]
    pub fn display_name(&self) -> String {
        match self.name.as_deref() {
            Some(name) if !name.is_empty() => name.to_string(),
            _ if self.profile_index == 0 => "default".to_string(),
            _ => format!("profile #{}", self.profile_index),
        }
    }
}
