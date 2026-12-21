use std::sync::Arc;

use alloy_dyn_abi::TypedData;
use alloy_eips::eip7702::{
    Authorization, SignedAuthorization, constants::EIP7702_DELEGATION_DESIGNATOR,
};
use alloy_primitives::{Address, Bytes, U256, address};
use alloy_rpc_types_eth::TransactionRequest;
use alloy_sol_types::{SolCall, eip712_domain};
use edw_network::{NetworkEndpoint, NetworkEndpointError};
use edw_primitives::Call;
use edw_signer::{EcdsaSigner, SignerError};

mod sol {
    use alloy_sol_types::sol;

    sol!(
        #[derive(serde::Serialize)]
        struct Call {
            address target;
            uint256 value;
            bytes data;
        }

        #[derive(serde::Serialize)]
        struct ExecuteBatch {
            Call[] calls;
            uint256 nonce;
        }

        contract SimpleDelegate {
            function nonce() external view returns (uint256);
            function executeBatch(
                Call[] calldata calls,
                uint8 v,
                bytes32 r,
                bytes32 s
            ) external;
        }
    );
}

pub const SIMPLE_DELEGATE_ADDRESS: Address = address!("0xACAe14c5d84EA4a1ddb84bFbDc1a62796677ACcA");

/// `SimpleDelegate` is a 7702-compatible delegate contract.
///
/// Loosely based on Safe's
/// [`SafeLite`](https://github.com/5afe/safe-eip7702/blob/main/safe-eip7702-contracts/contracts/experimental/SafeLite.sol)
/// contract. An address can authorize the `SimpleDelegate` contract with a 7702
/// authorization, then execute signed batches of calls. This is used for atomic
/// execution of multiple calls and gasless execution for the signer.
pub struct SimpleDelegate {
    network_id: u64,
    signer: Arc<dyn EcdsaSigner>,
    provider: Arc<dyn NetworkEndpoint>,
}

#[derive(Debug, thiserror::Error)]
pub enum SimpleDelegateError {
    #[error("address not authorized")]
    NotAuthorized,
    #[error("network error: {0}")]
    Network(#[from] NetworkEndpointError),
    #[error("signer error: {0}")]
    Signer(#[from] SignerError),
    #[error("sol error: {0}")]
    Sol(#[from] alloy_sol_types::Error),
}

impl SimpleDelegate {
    /// Creates a new `SimpleDelegate` instance.
    ///
    /// # Errors
    /// Returns an error if the signer's code is not delegated to the implementation
    /// address or if there is an RPC error.
    pub async fn new_with_implementation(
        signer: Arc<dyn EcdsaSigner>,
        implementation: Address,
        provider: Arc<dyn NetworkEndpoint>,
    ) -> Result<Self, SimpleDelegateError> {
        if provider.delegation_of(signer.address()).await? != Some(implementation) {
            return Err(SimpleDelegateError::NotAuthorized);
        }

        let network_id = provider.network_id().await?;
        Ok(Self {
            network_id,
            signer,
            provider,
        })
    }

    /// Returns a signed 7702 authorization for the given implementation address.
    ///
    /// # Errors
    /// Returns an error if an RPC error occurs or if the signer fails to sign
    /// the authorization.
    pub async fn authorize_implementation(
        signer: &dyn EcdsaSigner,
        nonce: u64,
        provider: &dyn NetworkEndpoint,
        implementation: Address,
    ) -> Result<SignedAuthorization, SimpleDelegateError> {
        let network_id = provider.network_id().await?;

        let authorization = Authorization {
            chain_id: U256::from(network_id),
            address: implementation,
            nonce,
        };

        let signature = signer.sign_authorization(&authorization).await?;
        Ok(authorization.into_signed(signature))
    }

    #[must_use]
    pub fn address(&self) -> Address {
        self.signer.address()
    }

    /// Signs a batch of calls to be executed by the `SimpleVault` contract. Returns
    /// a [`Call`] that can be submitted to this address to execute the batch.
    pub async fn batch_calls(&self, calls: &[Call]) -> Result<Call, SimpleDelegateError> {
        Self::signed_batch(
            self.signer.as_ref(),
            self.network_id,
            self.nonce().await?,
            calls,
        )
        .await
    }

    /// Signs `calls` for `signer` at delegate `nonce`, without reading it from the chain.
    ///
    /// The account does not need to be delegated yet. A transaction that carries the
    /// authorization can execute this call in the same inclusion.
    pub async fn signed_batch(
        signer: &dyn EcdsaSigner,
        network_id: u64,
        nonce: U256,
        calls: &[Call],
    ) -> Result<Call, SimpleDelegateError> {
        let calls: Vec<_> = calls
            .iter()
            .map(|call| sol::Call {
                target: call.target,
                value: call.value,
                data: call.data.clone(),
            })
            .collect();

        let batch = sol::ExecuteBatch {
            calls: calls.clone(),
            nonce,
        };
        let domain = eip712_domain! {
            name: "SimpleDelegate",
            version: "1",
            chain_id: network_id,
            verifying_contract: signer.address(),
        };
        let typed_data = TypedData::from_struct(&batch, Some(domain));
        let signature = signer.sign_typed_data(&typed_data).await?;
        let data = sol::SimpleDelegate::executeBatchCall {
            calls,
            v: u8::from(signature.v()) + 27,
            r: signature.r().into(),
            s: signature.s().into(),
        }
        .abi_encode()
        .into();

        Ok(Call::new(signer.address(), data, U256::ZERO))
    }

    async fn nonce(&self) -> Result<U256, SimpleDelegateError> {
        Self::on_chain_nonce(self.provider.as_ref(), self.address()).await
    }

    /// The delegate nonce stored at `address`, or an error if it has no `nonce()` function.
    pub async fn on_chain_nonce(
        provider: &dyn NetworkEndpoint,
        address: Address,
    ) -> Result<U256, SimpleDelegateError> {
        let call = sol::SimpleDelegate::nonceCall::new(());
        let data = provider
            .call(
                TransactionRequest::default()
                    .to(address)
                    .input(call.abi_encode().into()),
            )
            .await?;

        let nonce = sol::SimpleDelegate::nonceCall::abi_decode_returns(&data)?;
        Ok(nonce)
    }
}

/// Builds the EIP-7702 delegation designator bytecode that an EOA installs
/// on itself to delegate execution to `implementation`.
#[must_use]
pub fn delegation_designator_code(implementation: Address) -> Bytes {
    let mut code = Vec::with_capacity(23);
    code.extend_from_slice(&EIP7702_DELEGATION_DESIGNATOR);
    code.extend_from_slice(implementation.as_slice());
    Bytes::from(code)
}

#[cfg(test)]
mod tests {
    use alloy_dyn_abi::TypedData;
    use alloy_primitives::{Address, Bytes, U256};
    use alloy_sol_types::{Eip712Domain, SolStruct, eip712_domain};

    use super::*;

    fn domain() -> Eip712Domain {
        eip712_domain! {
            name: "SimpleDelegate",
            version: "1",
            chain_id: 1,
            verifying_contract: Address::repeat_byte(0x11),
        }
    }

    fn batch(call_count: u8) -> sol::ExecuteBatch {
        sol::ExecuteBatch {
            calls: (0..call_count)
                .map(|i| sol::Call {
                    target: Address::repeat_byte(0x20 + i),
                    value: U256::from(i),
                    data: Bytes::from(vec![i; usize::from(i)]),
                })
                .collect(),
            nonce: U256::from(7),
        }
    }

    /// The preimage of `EXECUTE_BATCH_TYPEHASH` in `contracts/src/SimpleDelegate.sol`, which
    /// hardcodes it. A field added, renamed or reordered on either side produces signatures
    /// `executeBatch` rejects.
    #[test]
    fn encoded_type_matches_the_contract_typehash() {
        assert_eq!(
            sol::ExecuteBatch::eip712_encode_type(),
            "ExecuteBatch(Call[] calls,uint256 nonce)Call(address target,uint256 value,bytes data)",
        );
    }

    /// [`SimpleDelegate::batch_calls`] signs through [`TypedData`], which rebuilds the encoding
    /// from the struct's serde representation rather than from its [`SolStruct`] impl. The
    /// array of structs and the dynamic `bytes` field are where the two can disagree.
    #[test]
    fn typed_data_hash_matches_execute_batch_sol_struct_hash() {
        for call_count in 0..3 {
            let batch = batch(call_count);

            let typed_data = TypedData::from_struct(&batch, Some(domain()));

            assert_eq!(
                typed_data.eip712_signing_hash().expect("typed data hash"),
                batch.eip712_signing_hash(&domain()),
                "hashes disagree for a batch of {call_count} call(s)",
            );
        }
    }
}
