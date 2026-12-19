use std::sync::Arc;

use alloy_primitives::{Address, Bytes, U256};
use alloy_rpc_types_eth::SignedAuthorization;
use alloy_sol_types::SolCall;

use crate::{
    asset::{self, AssetError, Erc20},
    delegate::simple::{SIMPLE_DELEGATE_ADDRESS, SimpleDelegate, SimpleDelegateError},
    network::endpoint::NetworkEndpointError,
    prelude::*,
    signer::Signer,
    vault::{Balance, Visibility},
};

const SIMPLE_VAULT_TAG: &str = "simple-vault";

/// `SimpleVault` is a basic [`Vault`] implementation that uses a signer-based wallet
/// to store and transfer assets through its address. It uses the`SimpleDelegate`
/// contract to allow the signer to authorize vault transactions for withdrawals.
pub struct SimpleVault {
    delegate: SimpleDelegate,
    provider: Arc<dyn NetworkEndpoint>,
}

#[derive(Debug, thiserror::Error)]
pub enum SimpleVaultError {
    #[error(transparent)]
    Delegate(#[from] SimpleDelegateError),
    #[error("address not authorized")]
    NotAuthorized,
    #[error("network error: {0}")]
    Network(#[from] NetworkEndpointError),
    #[error(transparent)]
    Asset(#[from] AssetError),
}

impl SimpleVault {
    /// Creates a new `SimpleVault` instance with the given signer and provider.
    ///
    /// # Errors
    /// Returns an error if the signer's address is not delegated to the `SimpleVault`
    /// implementation contract.
    pub async fn new(
        signer: Arc<dyn Signer>,
        provider: Arc<dyn NetworkEndpoint>,
    ) -> Result<Self, SimpleVaultError> {
        Self::new_with_implementation(signer, SIMPLE_DELEGATE_ADDRESS, provider).await
    }

    /// Returns a 7702 delegation authorization for the `SimpleVault` contract. The caller
    /// submits it; this does not check whether the address is already delegated.
    ///
    /// # Errors
    /// Returns an error if an RPC call fails or if the authorization cannot be signed.
    pub async fn authorization(
        signer: &dyn Signer,
        provider: &dyn NetworkEndpoint,
    ) -> Result<SignedAuthorization, SimpleVaultError> {
        Self::authorize_implementation(signer, SIMPLE_DELEGATE_ADDRESS, provider).await
    }

    /// Creates a new `SimpleVault` instance.
    ///
    /// # Errors
    /// Returns an error if the signer's code is not delegated to the implementation address,
    /// or if there is an RPC error.
    pub async fn new_with_implementation(
        signer: Arc<dyn Signer>,
        implementation: Address,
        provider: Arc<dyn NetworkEndpoint>,
    ) -> Result<Self, SimpleVaultError> {
        let delegate =
            SimpleDelegate::new_with_implementation(signer, implementation, provider.clone())
                .await?;

        Ok(Self { delegate, provider })
    }

    /// Submits the 7702 authorization transaction on-chain if the delegate is not already authorized
    /// for the signer's address.
    ///
    /// # Errors
    /// Returns an error if there is an RPC error or if the authorization cannot be signed.
    pub async fn authorize_implementation(
        signer: &dyn Signer,
        implementation: Address,
        provider: &dyn NetworkEndpoint,
    ) -> Result<SignedAuthorization, SimpleVaultError> {
        let nonce = provider.transaction_count(signer.address()).await?;
        let auth =
            SimpleDelegate::authorize_implementation(signer, nonce, provider, implementation)
                .await?;
        Ok(auth)
    }
}

#[async_trait::async_trait]
impl Vault for SimpleVault {
    fn tag(&self) -> &'static str {
        SIMPLE_VAULT_TAG
    }

    fn id(&self) -> VaultId {
        VaultId::Address(self.address())
    }

    fn visibility(&self) -> Visibility {
        Visibility::Public
    }

    async fn balance(&self, asset: &AssetId) -> Result<Balance, VaultError> {
        let amount = match asset {
            AssetId::Native => self.balance_native().await?,
            AssetId::Erc20(token) => self.balance_erc20(*token).await?,
        };
        Ok(Balance::spendable(amount))
    }
}

impl SimpleVault {
    pub fn deposit(
        &self,
        _from: Address,
        asset: &AssetId,
        amount: U256,
    ) -> Result<Vec<Call>, VaultError> {
        let calls = match asset {
            AssetId::Native => self.deposit_native(amount),
            AssetId::Erc20(token) => self.deposit_erc20(*token, amount),
        };
        Ok(calls)
    }

    pub async fn withdraw(
        &self,
        to: &VaultId,
        asset: &AssetId,
        amount: U256,
    ) -> Result<Vec<Call>, VaultError> {
        #[allow(irrefutable_let_patterns)]
        let VaultId::Address(address) = to else {
            return Err(VaultError::UnsupportedVaultId(to.clone()));
        };

        let calls = match asset {
            AssetId::Native => self.withdraw_native(*address, amount).await?,
            AssetId::Erc20(token) => self.withdraw_erc20(*address, *token, amount).await?,
        };
        Ok(calls)
    }

    fn address(&self) -> Address {
        self.delegate.address()
    }

    async fn balance_native(&self) -> Result<U256, SimpleVaultError> {
        let balance = self.provider.balance(self.address()).await?;
        Ok(balance)
    }

    async fn balance_erc20(&self, token: Address) -> Result<U256, SimpleVaultError> {
        Ok(asset::erc20_balance(self.provider.as_ref(), token, self.address()).await?)
    }

    fn deposit_native(&self, amount: U256) -> Vec<Call> {
        vec![Call::new(self.address(), Bytes::new(), amount)]
    }

    fn deposit_erc20(&self, token: Address, amount: U256) -> Vec<Call> {
        let data = Erc20::transferCall::new((self.address(), amount))
            .abi_encode()
            .into();
        vec![Call::new(token, data, U256::ZERO)]
    }

    /// Withdraws native tokens from the vault to the specific address.
    ///
    /// The vault's signer authorizes the withdrawal by returning a signed
    /// `executeBatch` call to the `SimpleDelegate` contract.
    async fn withdraw_native(
        &self,
        to: Address,
        amount: U256,
    ) -> Result<Vec<Call>, SimpleVaultError> {
        let call = Call::new(to, Bytes::new(), amount);
        let c = self.delegate.batch_calls(&[call]).await?;
        Ok(vec![c])
    }

    /// Withdraws ERC20 tokens from the vault to the specific address.
    ///
    /// The vault's signer authorizes the withdrawal by returning a signed
    /// `executeBatch` call to the `SimpleDelegate` contract.
    async fn withdraw_erc20(
        &self,
        to: Address,
        token: Address,
        amount: U256,
    ) -> Result<Vec<Call>, SimpleVaultError> {
        let data = Erc20::transferCall::new((to, amount)).abi_encode().into();

        let call = Call::new(token, data, U256::ZERO);
        let c = self.delegate.batch_calls(&[call]).await?;
        Ok(vec![c])
    }
}

impl From<SimpleVaultError> for VaultError {
    fn from(err: SimpleVaultError) -> Self {
        VaultError::Other(Box::new(err))
    }
}
