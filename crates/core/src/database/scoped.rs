use std::sync::Arc;

use zeroize::Zeroizing;

use super::{BatchOp, Database, DatabaseError};

/// Confines an inner [`Database`] to a keyspace.
///
/// Scoping alone is namespacing. Layered over [`super::encrypted::EncryptedDatabase`], the
/// prefix is part of the logical key, so records cannot be moved between scopes.
pub struct ScopedDatabase {
    db: Arc<dyn Database>,
    prefix: Vec<u8>,
}

impl ScopedDatabase {
    pub fn new(db: Arc<dyn Database>, prefix: &[u8]) -> Self {
        Self {
            db,
            prefix: prefix.to_vec(),
        }
    }

    /// Length-prefixes the scope so no two (scope, key) pairs can produce the same composed
    /// key. Plain concatenation would let scope `a` key `bc` collide with scope `ab` key `c`.
    fn scoped_key(&self, key: &[u8]) -> Vec<u8> {
        let len = self.prefix.len() as u32;
        let mut composed = Vec::with_capacity(size_of::<u32>() + self.prefix.len() + key.len());
        composed.extend_from_slice(&len.to_le_bytes());
        composed.extend_from_slice(&self.prefix);
        composed.extend_from_slice(key);
        composed
    }
}

#[async_trait::async_trait]
impl Database for ScopedDatabase {
    async fn lock(&self) -> Result<super::DatabaseGuard, DatabaseError> {
        self.db.lock().await
    }

    async fn get(&self, key: &[u8]) -> Result<Option<Zeroizing<Vec<u8>>>, DatabaseError> {
        self.db.get(&self.scoped_key(key)).await
    }

    async fn batch(&self, ops: Vec<BatchOp>) -> Result<(), DatabaseError> {
        let ops = ops
            .into_iter()
            .map(|op| match op {
                BatchOp::Put { key, value } => BatchOp::Put {
                    key: self.scoped_key(&key),
                    value,
                },
                BatchOp::Delete { key } => BatchOp::Delete {
                    key: self.scoped_key(&key),
                },
            })
            .collect();
        self.db.batch(ops).await
    }
}
