use alloy_network::TransactionBuilder;
use alloy_primitives::{Address, B256, U256};
use alloy_rpc_types_eth::TransactionRequest;
use alloy_sol_types::SolCall;

use super::{SafeOwner, SafeOwnerError, SafeTx, encode_signatures, sol};
use crate::{call::Call, network::endpoint::NetworkEndpointError, prelude::*};

/// A Safe that one of its owners approves alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SafeAccount {
    pub address: Address,
}

/// A Safe transaction approved by an owner, ready for any account to send.
pub struct SignedSafeTx {
    pub tx: SafeTx,
    pub hash: B256,
    /// The `execTransaction` call to send to the Safe.
    pub exec: Call,
}

#[derive(Debug, thiserror::Error)]
pub enum SafeError {
    #[error("network error: {0}")]
    Network(#[from] NetworkEndpointError),
    #[error(transparent)]
    Owner(#[from] SafeOwnerError),
    #[error("unexpected answer from the Safe: {0}")]
    Decode(#[from] alloy_sol_types::Error),
    #[error("{safe} has no contract code")]
    NotDeployed { safe: Address },
    #[error("{owner} is not an owner of Safe {safe}")]
    NotOwner { safe: Address, owner: Address },
    #[error(
        "Safe {safe} needs {threshold} approvals; only Safes one owner approves alone are supported"
    )]
    Threshold { safe: Address, threshold: U256 },
    #[error("the Safe would not run this transaction: {0}")]
    WouldFail(NetworkEndpointError),
    #[error("a Safe transaction needs at least one call")]
    NoCalls,
}

impl SafeAccount {
    #[must_use]
    pub const fn new(address: Address) -> Self {
        Self { address }
    }

    /// Errors unless the Safe exists, lists `owner`, and needs no other approval.
    ///
    /// # Errors
    /// [`SafeError::NotDeployed`], [`SafeError::NotOwner`] or [`SafeError::Threshold`], or a
    /// network or decoding error.
    pub async fn check_sole_owner(
        &self,
        owner: Address,
        endpoint: &dyn NetworkEndpoint,
    ) -> Result<(), SafeError> {
        if endpoint.code_at(self.address).await?.is_empty() {
            return Err(SafeError::NotDeployed { safe: self.address });
        }
        let owners = self.read(endpoint, sol::Safe::getOwnersCall {}).await?;
        if !owners.contains(&owner) {
            return Err(SafeError::NotOwner {
                safe: self.address,
                owner,
            });
        }
        let threshold = self.read(endpoint, sol::Safe::getThresholdCall {}).await?;
        if threshold != U256::from(1) {
            return Err(SafeError::Threshold {
                safe: self.address,
                threshold,
            });
        }
        Ok(())
    }

    /// The nonce the next Safe transaction must carry.
    ///
    /// # Errors
    /// On a network or decoding error.
    pub async fn nonce(&self, endpoint: &dyn NetworkEndpoint) -> Result<U256, SafeError> {
        self.read(endpoint, sol::Safe::nonceCall {}).await
    }

    /// Builds the Safe transaction for `calls`, has `owner` approve it, and checks that the
    /// Safe would run it when `payer` sends it, so a bad approval fails before any gas is spent.
    ///
    /// # Errors
    /// [`SafeError::NoCalls`] if `calls` is empty, [`SafeError::Owner`] if the owner declines
    /// or fails, [`SafeError::WouldFail`] if the simulated `execTransaction` reverts, or a
    /// network or decoding error.
    pub async fn approve(
        &self,
        calls: &[Call],
        owner: &dyn SafeOwner,
        payer: Address,
        endpoint: &dyn NetworkEndpoint,
    ) -> Result<SignedSafeTx, SafeError> {
        let chain_id = endpoint.network_id().await?;
        let tx =
            SafeTx::from_calls(calls, self.nonce(endpoint).await?).ok_or(SafeError::NoCalls)?;
        let hash = tx.hash(self.address, chain_id);
        let signature = owner.sign_safe_tx(&tx, self.address, chain_id).await?;
        let exec = tx.exec_call(
            self.address,
            encode_signatures(vec![(owner.owner(), signature)]),
        );
        let request = TransactionRequest::default()
            .from(payer)
            .to(exec.target)
            .with_input(exec.data.clone());
        let ran = endpoint.call(request).await.map_err(SafeError::WouldFail)?;
        if !sol::Safe::execTransactionCall::abi_decode_returns(&ran)? {
            return Err(SafeError::WouldFail(NetworkEndpointError::Backend(
                "execTransaction returned false".into(),
            )));
        }
        Ok(SignedSafeTx { tx, hash, exec })
    }

    async fn read<C: SolCall>(
        &self,
        endpoint: &dyn NetworkEndpoint,
        call: C,
    ) -> Result<C::Return, SafeError> {
        let request = TransactionRequest::default()
            .to(self.address)
            .with_input(call.abi_encode());
        Ok(C::abi_decode_returns(&endpoint.call(request).await?)?)
    }
}
