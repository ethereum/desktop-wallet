use std::{sync::Arc, time::Duration};

use alloy_network::{
    EthereumWallet, NetworkTransactionBuilder, TransactionBuilder, TransactionBuilder7702, TxSigner,
};
use alloy_primitives::{Address, B256};
use alloy_rpc_types_eth::TransactionRequest;
use alloy_signer_local::PrivateKeySigner;
use tracing::info;

use crate::{
    call::Call,
    delegate::simple::{SIMPLE_DELEGATE_ADDRESS, SimpleDelegate, SimpleDelegateError},
    executor::{CallId, CallReceipt, Executor, ExecutorError, ExecutorId},
    network::endpoint::NetworkEndpointError,
    prelude::*,
    signer::{
        Signer,
        simple::{SimpleSigner, SimpleSignerError},
    },
};

const SIMPLE_EXECUTOR_TAG: &str = "simple-executor";

/// The delegate refuses to build until the delegation is on-chain.
const AUTHORIZATION_TIMEOUT: Duration = Duration::from_secs(30);
const AUTHORIZATION_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// `SimpleExecutor` is a basic [`Executor`] implementation that uses an signer-based
/// wallet to execute calls through the `SimpleDelegate` contract.
pub struct SimpleExecutor {
    delegate: SimpleDelegate,
    wallet: EthereumWallet,
    provider: Arc<dyn NetworkEndpoint>,
}

#[derive(Debug, thiserror::Error)]
pub enum SimpleExecutorError {
    #[error(transparent)]
    Delegate(#[from] SimpleDelegateError),
    #[error("signer error: {0}")]
    Signer(#[from] SimpleSignerError),
    #[error("network error: {0}")]
    Network(#[from] NetworkEndpointError),
    #[error("transaction builder error: {0}")]
    Builder(#[from] alloy_network::TransactionBuilderError<alloy_network::Ethereum>),
    #[error("authorization {tx} was not mined within {timeout:?}")]
    AuthorizationNotMined { tx: B256, timeout: Duration },
    #[error("transaction failed with status code")]
    TransactionFailed,
}

impl SimpleExecutor {
    /// Creates a new `SimpleExecutor`. If the signer has not already delegated to
    /// the `SimpleDelegate` implementation contract, this method will automatically
    /// submit the 7702 authorization.
    ///
    /// # Errors
    /// Returns an error if there is a RPC error.
    pub async fn new(
        signer: Arc<dyn Signer>,
        provider: Arc<dyn NetworkEndpoint>,
    ) -> Result<Self, SimpleExecutorError> {
        Self::new_with_implementation(signer, SIMPLE_DELEGATE_ADDRESS, provider).await
    }

    /// Creates a new `SimpleExecutor` with a random signer
    ///
    /// # Errors
    /// Returns an error if there is a RPC error.
    pub async fn new_with_random(
        provider: Arc<dyn NetworkEndpoint>,
        db: Arc<dyn Database>,
    ) -> Result<Self, SimpleExecutorError> {
        let signer =
            SimpleSigner::new(PrivateKeySigner::random().credential().clone(), &db).await?;
        Self::new(Arc::new(signer), provider).await
    }

    /// Creates a new `SimpleExecutor` instance.
    ///
    /// # Errors
    /// Returns an error if there is a RPC error.
    pub async fn new_with_implementation(
        signer: Arc<dyn Signer>,
        implementation: Address,
        provider: Arc<dyn NetworkEndpoint>,
    ) -> Result<Self, SimpleExecutorError> {
        Self::authorize_if_missing(implementation, &signer, provider.as_ref()).await?;

        let delegate = SimpleDelegate::new_with_implementation(
            signer.clone(),
            implementation,
            provider.clone(),
        )
        .await?;

        let wallet = EthereumWallet::new(signer);
        Ok(Self {
            delegate,
            wallet,
            provider,
        })
    }

    /// Submits the 7702 authorization transaction on-chain if the delegate is not already authorized
    /// for the signer's address.
    async fn authorize_if_missing(
        implementation: Address,
        signer: &Arc<dyn Signer>,
        provider: &dyn NetworkEndpoint,
    ) -> Result<(), SimpleExecutorError> {
        let delegator = signer.address();
        if provider.delegation_of(delegator).await? == Some(implementation) {
            return Ok(());
        }

        info!(
            "Authorization missing for delegate {implementation:} and signer {delegator:}, authorizing...",
        );

        //? nonce + 1 to account for the authorization transaction
        let nonce = provider.transaction_count(delegator).await? + 1;
        let auth = SimpleDelegate::authorize_implementation(
            signer.as_ref(),
            nonce,
            provider,
            implementation,
        )
        .await?;

        let tx = TransactionRequest::default()
            .to(Address::ZERO)
            .with_authorization_list(vec![auth]);
        let wallet = EthereumWallet::new(signer.clone());
        let envelope = provider
            .fill_transaction(tx, delegator)
            .await?
            .build(&wallet)
            .await?;

        let hash = provider.send_transaction(envelope).await?;
        if provider
            .await_receipt(hash, AUTHORIZATION_TIMEOUT, AUTHORIZATION_POLL_INTERVAL)
            .await?
            .is_none()
        {
            return Err(SimpleExecutorError::AuthorizationNotMined {
                tx: hash,
                timeout: AUTHORIZATION_TIMEOUT,
            });
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl Executor for SimpleExecutor {
    fn tag(&self) -> &'static str {
        SIMPLE_EXECUTOR_TAG
    }

    fn id(&self) -> ExecutorId {
        ExecutorId::Address(self.address())
    }

    fn address(&self) -> Address {
        self.delegate.address()
    }

    async fn execute(&self, calls: &[Call]) -> Result<CallId, ExecutorError> {
        let txhash = self.send(calls).await?;
        Ok(CallId(txhash))
    }

    async fn receipt(&self, id: CallId) -> Result<Option<CallReceipt>, ExecutorError> {
        let hash = id.0;
        let receipt = self
            .provider
            .receipt(hash)
            .await
            .map_err(|e| ExecutorError::Other(Box::new(e)))?;

        let Some(_receipt) = receipt else {
            return Ok(None);
        };

        Ok(Some(CallReceipt))
    }
}

impl SimpleExecutor {
    async fn send(&self, calls: &[Call]) -> Result<B256, SimpleExecutorError> {
        let call = self.delegate.batch_calls(calls).await?;

        let tx = TransactionRequest::default()
            .to(call.target)
            .value(call.value)
            .with_input(call.data);
        let envelope = self
            .provider
            .fill_transaction(tx, self.wallet.default_signer().address())
            .await?
            .build(&self.wallet)
            .await?;

        Ok(self.provider.send_transaction(envelope).await?)
    }
}

impl From<SimpleExecutorError> for ExecutorError {
    fn from(err: SimpleExecutorError) -> Self {
        ExecutorError::Other(Box::new(err))
    }
}
