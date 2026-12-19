#![doc = include_str!("../README.md")]

use alloy_primitives::{Address, B256};

mod call;

pub use call::Call;

/// Ethereum call executor.
#[async_trait::async_trait]
pub trait Executor: Send + Sync {
    /// Returns the address of the executor.
    fn address(&self) -> Address;

    /// Sends a list of [`Call`]s for execution. Returns a [`CallId`] that can
    /// be used to retrieve the receipt of the execution.
    ///
    /// This method will return immediately after the calls have been sent for
    /// execution, and does not wait for execution to complete or for a receipt
    /// to be available.
    async fn execute(&self, calls: &[Call]) -> Result<CallId, ExecutorError>;

    /// Retrieves the receipt of a previously sent [`Call`] using its [`CallId`].
    ///
    /// If the receipt is not yet available, this method will return `None`.
    async fn receipt(&self, id: CallId) -> Result<Option<CallReceipt>, ExecutorError>;
}

/// A unique identifier for a [`Call`] that has been sent for execution.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct CallId(pub B256);

/// A receipt for a [`Call`] that has been executed.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CallReceipt;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExecutorError {
    #[error(transparent)]
    Other(Box<dyn std::error::Error + Send + Sync>),
}
