use std::sync::Mutex;

use zeroize::Zeroizing;

use super::{BatchOp, Database, DatabaseError};

#[derive(Default)]
pub struct MemoryDatabase {
    store: Mutex<std::collections::HashMap<Vec<u8>, Vec<u8>>>,
}

#[derive(Debug, thiserror::Error)]
#[error("Memory database error")]
pub struct MemoryDatabaseError;

impl MemoryDatabase {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub fn keys(&self) -> Result<Vec<Vec<u8>>, DatabaseError> {
        let store = self
            .store
            .lock()
            .map_err(|_| DatabaseError::Other(Box::new(MemoryDatabaseError)))?;
        Ok(store.keys().cloned().collect())
    }
}

#[async_trait::async_trait]
impl Database for MemoryDatabase {
    async fn get(&self, key: &[u8]) -> Result<Option<Zeroizing<Vec<u8>>>, DatabaseError> {
        let store = self
            .store
            .lock()
            .map_err(|_| DatabaseError::Other(Box::new(MemoryDatabaseError)))?;
        Ok(store.get(key).cloned().map(Zeroizing::new))
    }

    async fn batch(&self, ops: Vec<BatchOp>) -> Result<(), DatabaseError> {
        let mut store = self
            .store
            .lock()
            .map_err(|_| DatabaseError::Other(Box::new(MemoryDatabaseError)))?;
        for op in ops {
            match op {
                BatchOp::Put { key, value } => {
                    store.insert(key, value.to_vec());
                }
                BatchOp::Delete { key } => {
                    store.remove(&key);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn batch_applies_operations_in_order() {
        let db = MemoryDatabase::new();
        db.put(b"stale", b"old").await.unwrap();

        db.batch(vec![
            BatchOp::put(b"first", b"one"),
            BatchOp::delete(b"stale"),
            BatchOp::put(b"first", b"two"),
        ])
        .await
        .unwrap();

        assert_eq!(&*db.get(b"first").await.unwrap().unwrap(), b"two");
        assert!(db.get(b"stale").await.unwrap().is_none());
    }
}
