#![doc = include_str!("../README.md")]

use std::sync::Arc;

use alloy_primitives::{Address, Bytes, U256};
use alloy_rpc_types_eth::TransactionRequest;
use alloy_sol_types::{SolCall, sol};
use edw_network::{NetworkEndpoint, NetworkEndpointError};
use edw_primitives::{AssetId, Call};
use edw_vault::{Vault, VaultError, Visibility};

sol!(
    contract Erc20 {
        function balanceOf(address) external view returns (uint256);
        function transfer(address to, uint256 amount) external returns (bool);
    }
);

/// A view-only [`Vault`] for an Ethereum address.
pub struct AddressVault {
    address: Address,
    provider: Arc<dyn NetworkEndpoint>,
}

#[derive(Debug, thiserror::Error)]
pub enum AddressVaultError {
    #[error("{0} returned no valid balance")]
    NoBalance(Address),
    #[error("network error: {0}")]
    Network(#[from] NetworkEndpointError),
}

impl AddressVault {
    #[must_use]
    pub fn new(address: Address, provider: Arc<dyn NetworkEndpoint>) -> Self {
        Self { address, provider }
    }

    /// Returns the Ethereum address associated with this vault.
    #[must_use]
    pub fn address(&self) -> Address {
        self.address
    }

    /// Creates a call to transfer the specified `amount` of the given `asset` to the `to` address.
    #[must_use]
    pub fn transfer(&self, to: Address, asset: &AssetId, amount: U256) -> Call {
        match asset {
            AssetId::Native { .. } => Call::new(to, Bytes::new(), amount),
            AssetId::Erc20 { address, .. } => {
                let calldata = Erc20::transferCall::new((to, amount)).abi_encode();
                Call::new(*address, calldata.into(), U256::ZERO)
            }
        }
    }

    async fn amount(&self, asset: &AssetId) -> Result<U256, AddressVaultError> {
        match asset {
            AssetId::Native { .. } => Ok(self.provider.balance(self.address).await?),
            AssetId::Erc20 { address: token, .. } => self.erc20_amount(*token).await,
        }
    }

    async fn erc20_amount(&self, token: Address) -> Result<U256, AddressVaultError> {
        let call = Erc20::balanceOfCall::new((self.address,));
        let data = self
            .provider
            .call(
                TransactionRequest::default()
                    .to(token)
                    .input(call.abi_encode().into()),
            )
            .await?;
        Erc20::balanceOfCall::abi_decode_returns(&data)
            .map_err(|_| AddressVaultError::NoBalance(token))
    }
}

#[async_trait::async_trait]
impl Vault for AddressVault {
    fn visibility(&self) -> Visibility {
        Visibility::Public
    }

    async fn balance(&self, asset: &AssetId) -> Result<U256, VaultError> {
        Ok(self.amount(asset).await?)
    }
}

impl From<AddressVaultError> for VaultError {
    fn from(err: AddressVaultError) -> Self {
        VaultError::Other(Box::new(err))
    }
}

#[cfg(test)]
mod tests {
    use alloy_primitives::{Bytes, address};
    use alloy_transport::mock::Asserter;
    use edw_network::test_support::mocked_provider;

    use super::*;

    const TOKEN: Address = address!("0x1111111111111111111111111111111111111111");

    fn vault(asserter: &Asserter) -> AddressVault {
        AddressVault {
            address: Address::repeat_byte(0xaa),
            provider: mocked_provider(asserter),
        }
    }

    #[tokio::test]
    async fn a_native_balance_is_read_from_the_address() {
        let asserter = Asserter::new();
        asserter.push_success(&U256::from(7));

        let balance = vault(&asserter)
            .balance(&AssetId::Native { chain_id: 1 })
            .await
            .unwrap();

        assert_eq!(balance, U256::from(7));
    }

    #[tokio::test]
    async fn an_erc20_balance_is_read_by_a_contract_call() {
        let asserter = Asserter::new();
        // Too long for a quantity, so only a contract call's reply decodes it.
        asserter.push_success(&Bytes::from(
            [U256::from(9).to_be_bytes::<32>(), [0; 32]].concat(),
        ));

        let balance = vault(&asserter)
            .balance(&AssetId::Erc20 {
                chain_id: 1,
                address: TOKEN,
            })
            .await
            .unwrap();

        assert_eq!(balance, U256::from(9));
    }
}
