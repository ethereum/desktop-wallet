use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Which kind of vault this is, and the id its own records are kept under.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultRecord {
    pub kind: VaultKind,
    pub id: Uuid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VaultKind {
    Address,
}

impl VaultRecord {
    /// A record for a new vault of `kind`, with an id no other vault uses.
    #[must_use]
    pub fn new(kind: VaultKind) -> Self {
        Self {
            kind,
            id: Uuid::new_v4(),
        }
    }
}

impl fmt::Display for VaultKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Address => write!(f, "address"),
        }
    }
}
