use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Which kind of vault this is, and the id its own records are kept under.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultRecord {
    pub tag: String,
    pub id: Uuid,
}

impl VaultRecord {
    /// A record for a new vault of `tag`, with an id no other vault uses.
    #[must_use]
    pub fn new(tag: &str) -> Self {
        Self {
            tag: tag.to_string(),
            id: Uuid::new_v4(),
        }
    }
}
