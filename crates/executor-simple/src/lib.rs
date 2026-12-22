use std::{sync::Arc, time::Duration};

use alloy_network::{
    EthereumWallet, NetworkTransactionBuilder, TransactionBuilder, TransactionBuilder7702, TxSigner,
};
use alloy_primitives::{Address, B256, U256};
use alloy_rpc_types_eth::TransactionRequest;
use edw_executor::{CallId, CallReceipt, Executor, ExecutorError, Fee, Prepared};
use edw_network::{NetworkEndpoint, NetworkEndpointError};
use edw_primitives::{AssetId, Call};
use edw_signer::EcdsaSigner;
use edw_simple_delegate::{SIMPLE_DELEGATE_ADDRESS, SimpleDelegate, SimpleDelegateError};
use tracing::info;

/// The delegate refuses to build until the delegation is on-chain.
const AUTHORIZATION_TIMEOUT: Duration = Duration::from_secs(30);
const AUTHORIZATION_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// A simple executor that uses a signer-based 7702 wallet to execute calls.
pub struct SimpleExecutor {
    delegate: SimpleDelegate,
    wallet: EthereumWallet,
    provider: Arc<dyn NetworkEndpoint>,
}

#[derive(Debug, thiserror::Error)]
pub enum SimpleExecutorError {
    #[error(transparent)]
    Delegate(#[from] SimpleDelegateError),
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
    /// Creates a new `SimpleExecutor`.
    ///
    /// If the signer has not already delegated to the `SimpleDelegate` implementation
    /// contract, this method will automatically submit the 7702 authorization.
    pub async fn new(
        signer: Arc<dyn EcdsaSigner>,
        provider: Arc<dyn NetworkEndpoint>,
    ) -> Result<Self, SimpleExecutorError> {
        Self::new_with_implementation(signer, SIMPLE_DELEGATE_ADDRESS, provider).await
    }

    /// Creates a new `SimpleExecutor` with a specific implementation address.
    pub async fn new_with_implementation(
        signer: Arc<dyn EcdsaSigner>,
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

    async fn authorize_if_missing(
        implementation: Address,
        signer: &Arc<dyn EcdsaSigner>,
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
        let network_id = provider.network_id().await?;
        let auth = SimpleDelegate::authorize_implementation(
            signer.as_ref(),
            U256::from(network_id),
            nonce,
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
    fn address(&self) -> Address {
        self.delegate.address()
    }

    async fn prepare(&self, calls: &[Call]) -> Result<Prepared, ExecutorError> {
        let call = self
            .delegate
            .batch_calls(calls)
            .await
            .map_err(ExecutorError::other)?;
        let tx = TransactionRequest::default()
            .to(call.target)
            .value(call.value)
            .with_input(call.data);

        let filled = self
            .provider
            .fill_transaction(tx, self.wallet.default_signer().address())
            .await
            .map_err(ExecutorError::other)?;

        let max_fee = U256::from(filled.fee_cap().unwrap_or_default())
            .saturating_mul(U256::from(filled.gas.unwrap_or_default()));

        let fee = Fee::new(
            AssetId::Native {
                chain_id: self
                    .provider
                    .network_id()
                    .await
                    .map_err(ExecutorError::other)?,
            },
            max_fee,
        );
        let payload = serde_json::to_vec(&filled)
            .map_err(ExecutorError::other)?
            .into();

        Ok(Prepared::new(calls.to_vec(), fee, payload))
    }

    async fn execute(&self, prepared: Prepared) -> Result<CallId, ExecutorError> {
        let filled: TransactionRequest =
            serde_json::from_slice(prepared.payload()).map_err(ExecutorError::other)?;
        let envelope = filled
            .build(&self.wallet)
            .await
            .map_err(ExecutorError::other)?;

        let hash = self
            .provider
            .send_transaction(envelope)
            .await
            .map_err(ExecutorError::other)?;
        Ok(CallId(hash))
    }

    async fn receipt(&self, id: CallId) -> Result<Option<CallReceipt>, ExecutorError> {
        let hash = id.0;
        let receipt = self
            .provider
            .receipt(hash)
            .await
            .map_err(|e| ExecutorError::Other(Box::new(e)))?;

        let Some(receipt) = receipt else {
            return Ok(None);
        };

        Ok(Some(CallReceipt {
            transaction_hash: hash,
            gas_used: receipt.gas_used as u128,
            gas_price: receipt.effective_gas_price,
            status: receipt.status(),
        }))
    }
}

impl From<SimpleExecutorError> for ExecutorError {
    fn from(err: SimpleExecutorError) -> Self {
        ExecutorError::Other(Box::new(err))
    }
}
