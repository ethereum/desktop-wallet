use std::sync::Arc;

use alloy_eips::eip7702::constants::{EIP7702_DELEGATION_DESIGNATOR, PER_EMPTY_ACCOUNT_COST};
use alloy_network::{
    NetworkTransactionBuilder, TransactionBuilder, TransactionBuilder7702, TxSigner,
};
use alloy_primitives::{Address, U256};
use alloy_rpc_types_eth::{
    Authorization, TransactionRequest,
    state::{AccountOverride, StateOverride},
};
use edw_executor::{CallId, CallReceipt, Executor, ExecutorError, Fee, Prepared};
use edw_network::{NetworkEndpoint, NetworkEndpointError};
use edw_primitives::{AssetId, Call};
use edw_signer::{EcdsaSigner, SignerError};
use kohaku_userop_kit::smart_account::{
    Call as AccountCall, SIMPLE_7702_ACCOUNT_IMPLEMENTATION_V08, Simple7702Account, SmartAccount,
};

use crate::endpoint_reader::EndpointReader;

mod endpoint_reader;

/// An executor for an account delegated under EIP-7702 to a `Simple7702Account`.
pub struct SimpleExecutor {
    account: Simple7702Account,
    signer: Arc<dyn EcdsaSigner>,
    provider: Arc<dyn NetworkEndpoint>,
}

#[derive(Debug, thiserror::Error)]
pub enum SimpleExecutorError {
    #[error("network error: {0}")]
    Network(#[from] NetworkEndpointError),
    #[error("the smart account implementation {0} is missing on this network")]
    MissingImplementation(Address),
    #[error("transaction failed with status code")]
    TransactionFailed,
}

impl SimpleExecutor {
    /// Creates a new `SimpleExecutor` delegating to the `Simple7702Account` v0.8 implementation.
    pub async fn new(
        signer: Arc<dyn EcdsaSigner>,
        provider: Arc<dyn NetworkEndpoint>,
    ) -> Result<Self, SimpleExecutorError> {
        Self::new_with_implementation(signer, SIMPLE_7702_ACCOUNT_IMPLEMENTATION_V08, provider)
            .await
    }

    /// Creates a new `SimpleExecutor` with a specific implementation address.
    ///
    /// `implementation` must be a `Simple7702Account` deployment.
    pub async fn new_with_implementation(
        signer: Arc<dyn EcdsaSigner>,
        implementation: Address,
        provider: Arc<dyn NetworkEndpoint>,
    ) -> Result<Self, SimpleExecutorError> {
        if provider.code_at(implementation).await?.is_empty() {
            return Err(SimpleExecutorError::MissingImplementation(implementation));
        }

        let account = Simple7702Account::new(
            EndpointReader(provider.clone()),
            signer.address(),
            implementation,
            provider.network_id().await?,
        );

        Ok(Self {
            account,
            signer,
            provider,
        })
    }

    fn estimate_state(&self, authorization: Option<&Authorization>) -> StateOverride {
        let mut account = AccountOverride::default().with_balance(U256::MAX >> 1);
        if let Some(authorization) = authorization {
            let code = [
                EIP7702_DELEGATION_DESIGNATOR.as_slice(),
                authorization.address.as_slice(),
            ]
            .concat();
            account = account.with_code(code);
        }
        StateOverride::from_iter([(self.account.address(), account)])
    }
}

#[async_trait::async_trait]
impl Executor for SimpleExecutor {
    fn address(&self) -> Address {
        self.account.address()
    }

    async fn prepare(&self, calls: &[Call]) -> Result<Prepared, ExecutorError> {
        let batch: Vec<AccountCall> = calls
            .iter()
            .map(|call| AccountCall {
                to: call.target,
                value: call.value,
                data: call.data.clone(),
            })
            .collect();
        let tx = TransactionRequest::default()
            .to(self.account.address())
            .with_input(self.account.encode_calls(&batch));

        let authorization = self
            .account
            .self_authorization()
            .await
            .map_err(ExecutorError::other)?;
        let overrides = self.estimate_state(authorization.as_ref());

        let mut filled = self
            .provider
            .fill_transaction_with_overrides(tx, self.account.address(), &overrides)
            .await
            .map_err(ExecutorError::other)?;
        if authorization.is_some() {
            //? The estimate saw the delegation as already made because of overrides, so manually add the cost.
            filled.set_gas_limit(filled.gas.unwrap_or_default() + PER_EMPTY_ACCOUNT_COST);
        }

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
        let payload = serde_json::to_vec(&(filled, authorization))
            .map_err(ExecutorError::other)?
            .into();

        Ok(Prepared::new(calls.to_vec(), fee, payload))
    }

    async fn execute(&self, prepared: Prepared) -> Result<CallId, ExecutorError> {
        let (mut filled, authorization): (TransactionRequest, Option<Authorization>) =
            serde_json::from_slice(prepared.payload()).map_err(ExecutorError::other)?;

        if let Some(authorization) = authorization {
            let signature = self.signer.sign_authorization(&authorization).await;
            let signature = match signature {
                Ok(s) => s,
                Err(SignerError::Rejected) => return Err(ExecutorError::Rejected),
                Err(e) => return Err(ExecutorError::other(e)),
            };
            filled.set_authorization_list(vec![authorization.into_signed(signature)]);
        }

        let mut tx = filled.build_unsigned().map_err(ExecutorError::other)?;
        let signature = EcdsaSigner::sign_transaction(&*self.signer, &mut tx)
            .await
            .map_err(signer_error)?;
        let envelope = tx.into_envelope(signature);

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
            gas_used: u128::from(receipt.gas_used),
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

fn signer_error(e: SignerError) -> ExecutorError {
    match e {
        SignerError::Rejected => ExecutorError::Rejected,
        _ => ExecutorError::other(e),
    }
}
