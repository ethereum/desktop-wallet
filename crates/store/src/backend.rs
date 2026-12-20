//! The seam a storage engine implements.

use std::collections::BTreeMap;

/// Pending changes by storage key.
pub type Changes = BTreeMap<Vec<u8>, Change>;

#[async_trait::async_trait]
pub trait Backend: Send + Sync {
    /// Begins a new read transaction.
    ///
    /// Reads must reflect a consistent snapshot of the latest commit. Partial
    /// commits and commits made after the transaction began must not be visible.
    async fn begin_read(&self) -> Result<Box<dyn BackendRead>, BackendError>;
    /// Begins a new write transaction.
    ///
    /// Only one write transaction can exist at a time. Implementations should
    /// yield rather than blocking if another write transaction is active.
    async fn begin_write(&self) -> Result<Box<dyn BackendWrite>, BackendError>;
}

#[async_trait::async_trait]
pub trait BackendRead: Send {
    async fn get(&mut self, key: &[u8]) -> Result<Option<Vec<u8>>, BackendError>;
}

#[async_trait::async_trait]
pub trait BackendWrite: BackendRead {
    /// Applies `changes` atomically and ends the transaction.
    async fn commit(self: Box<Self>, changes: Changes) -> Result<(), BackendError>;
}

/// A write operation on a single storage key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Put(Vec<u8>),
    Delete,
}

#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct BackendError(Box<dyn std::error::Error + Send + Sync>);

impl BackendError {
    pub fn new(error: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self(Box::new(error))
    }
}
