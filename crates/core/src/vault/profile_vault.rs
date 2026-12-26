use std::fmt;

use edw_vault::Vault;
use edw_vault_address::AddressVault;
use edw_vault_stealth::StealthVault;

/// A vault held by a profile.
pub enum ProfileVault {
    Address(AddressVault),
    Stealth(Box<StealthVault>),
}

impl ProfileVault {
    #[must_use]
    pub fn as_vault(&self) -> &dyn Vault {
        match self {
            Self::Address(vault) => vault,
            Self::Stealth(vault) => vault.as_ref(),
        }
    }
}

impl fmt::Display for ProfileVault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Address(_) => write!(f, "address"),
            Self::Stealth(_) => write!(f, "stealth"),
        }
    }
}

impl From<AddressVault> for ProfileVault {
    fn from(vault: AddressVault) -> Self {
        Self::Address(vault)
    }
}

impl From<StealthVault> for ProfileVault {
    fn from(vault: StealthVault) -> Self {
        Self::Stealth(Box::new(vault))
    }
}
