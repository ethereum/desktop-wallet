#![doc = include_str!("../README.md")]

use std::time::Duration;

use alloy_primitives::{Address, B256};
use edw_primitives::Call;

/// How often [`Executor::await_call`] re-checks for a receipt.
const RECEIPT_POLL_INTERVAL: Duration = Duration::from_millis(50);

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

    /// Polls [`Executor::receipt`] until the call is executed or `timeout` elapses.
    ///
    /// A caller that asserts on chain state straight after [`Executor::execute`] is racing
    /// the block, since `execute` returns on submission.
    ///
    /// # Errors
    /// Returns [`ExecutorError::NotExecuted`] if no receipt appears within `timeout`.
    async fn await_call(
        &self,
        id: CallId,
        timeout: Duration,
    ) -> Result<CallReceipt, ExecutorError> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if let Some(receipt) = self.receipt(id).await? {
                return Ok(receipt);
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(ExecutorError::NotExecuted { id, timeout });
            }
            tokio::time::sleep(RECEIPT_POLL_INTERVAL).await;
        }
    }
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
    #[error("call {id:?} was not executed within {timeout:?}")]
    NotExecuted { id: CallId, timeout: Duration },
    #[error(transparent)]
    Other(Box<dyn std::error::Error + Send + Sync>),
}
