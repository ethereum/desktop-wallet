#![doc = include_str!("../README.md")]

use std::time::Duration;

use alloy_primitives::{Address, B256, Bytes, U256};
use edw_primitives::{AssetId, Call};

/// How often [`Executor::await_call`] re-checks for a receipt.
const RECEIPT_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Ethereum call executor.
#[async_trait::async_trait]
pub trait Executor: Send + Sync {
    /// Returns the address of the executor.
    fn address(&self) -> Address;

    /// Prepares a list of [`Call`]s for execution, returning a [`Prepared`] request.
    ///
    /// Implementations should not sign or submit transactions within this method.
    async fn prepare(&self, calls: &[Call]) -> Result<Prepared, ExecutorError>;

    /// Executes a previously prepared request.
    async fn execute(&self, prepared: Prepared) -> Result<CallId, ExecutorError>;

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

/// A prepared execution request.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Prepared {
    pub calls: Vec<Call>,
    pub fee: Fee,
    payload: Bytes,
}

/// Execution fee specification.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Fee {
    pub asset: AssetId,
    pub max: U256,
}

/// A unique identifier for a [`Call`] that has been sent for execution.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct CallId(pub B256);

/// A receipt for a [`Call`] that has been executed.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CallReceipt {
    pub transaction_hash: B256,
    pub gas_used: u128,
    pub gas_price: u128,
    pub status: bool,
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExecutorError {
    #[error("call {id:?} was not executed within {timeout:?}")]
    NotExecuted { id: CallId, timeout: Duration },
    #[error("call was rejected")]
    Rejected,
    #[error(transparent)]
    Other(Box<dyn std::error::Error + Send + Sync>),
}

impl Prepared {
    #[must_use]
    pub fn new(calls: Vec<Call>, fee: Fee, payload: Bytes) -> Self {
        Self {
            calls,
            fee,
            payload,
        }
    }

    pub fn payload(&self) -> &Bytes {
        &self.payload
    }
}

impl Fee {
    #[must_use]
    pub fn new(asset: AssetId, max: U256) -> Self {
        Self { asset, max }
    }
}

impl ExecutorError {
    pub fn other<E>(err: E) -> Self
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        ExecutorError::Other(Box::new(err))
    }
}
