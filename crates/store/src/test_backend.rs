use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use crate::{Backend, BackendError, BackendRead, BackendWrite, Change, Changes};

/// In-memory [`Backend`] for this crate's tests.
#[derive(Clone, Default)]
pub struct MemoryBackend {
    records: Arc<Mutex<BTreeMap<Vec<u8>, Vec<u8>>>>,
}

struct MemoryTx {
    records: Arc<Mutex<BTreeMap<Vec<u8>, Vec<u8>>>>,
}

impl MemoryBackend {
    pub fn entries(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        let records = self.records.lock().unwrap();
        records
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }

    fn tx(&self) -> MemoryTx {
        MemoryTx {
            records: self.records.clone(),
        }
    }
}

#[async_trait::async_trait]
impl Backend for MemoryBackend {
    async fn begin_read(&self) -> Result<Box<dyn BackendRead>, BackendError> {
        Ok(Box::new(self.tx()))
    }

    async fn begin_write(&self) -> Result<Box<dyn BackendWrite>, BackendError> {
        Ok(Box::new(self.tx()))
    }
}

#[async_trait::async_trait]
impl BackendRead for MemoryTx {
    async fn get(&mut self, key: &[u8]) -> Result<Option<Vec<u8>>, BackendError> {
        Ok(self.records.lock().unwrap().get(key).cloned())
    }
}

#[async_trait::async_trait]
impl BackendWrite for MemoryTx {
    async fn commit(self: Box<Self>, changes: Changes) -> Result<(), BackendError> {
        let mut records = self.records.lock().unwrap();
        for (key, change) in changes {
            match change {
                Change::Put(value) => records.insert(key, value),
                Change::Delete => records.remove(&key),
            };
        }
        Ok(())
    }
}
