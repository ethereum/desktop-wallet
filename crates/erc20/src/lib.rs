use alloy_primitives::{Address, U256};
use alloy_rpc_types_eth::TransactionRequest;
use alloy_sol_types::SolCall;
use edw_network::{NetworkEndpoint, NetworkEndpointError};
use edw_primitives::Call;

pub struct Erc20<'a> {
    endpoint: &'a dyn NetworkEndpoint,
    address: Address,
}

#[derive(Debug, thiserror::Error)]
pub enum Erc20Error {
    #[error("network error: {0}")]
    NetworkError(#[from] NetworkEndpointError),
    #[error("abi error: {0}")]
    AbiError(#[from] alloy_sol_types::Error),
}

mod sol {
    alloy_sol_types::sol!(
        contract Erc20 {
            function name() external view returns (string);
            function symbol() external view returns (string);
            function decimals() external view returns (uint8);

            function balanceOf(address owner) external view returns (uint256);
            function transfer(address to, uint256 amount) external returns (bool);
        }
    );
}

impl<'a> Erc20<'a> {
    pub fn new(endpoint: &'a dyn NetworkEndpoint, address: Address) -> Self {
        Self { endpoint, address }
    }

    pub fn address(&self) -> Address {
        self.address
    }

    pub async fn name(&self) -> Result<String, Erc20Error> {
        self.call(sol::Erc20::nameCall {}).await
    }

    pub async fn symbol(&self) -> Result<String, Erc20Error> {
        self.call(sol::Erc20::symbolCall {}).await
    }

    pub async fn decimals(&self) -> Result<u8, Erc20Error> {
        self.call(sol::Erc20::decimalsCall {}).await
    }

    pub async fn balance_of(&self, owner: Address) -> Result<U256, Erc20Error> {
        self.call(sol::Erc20::balanceOfCall { owner }).await
    }

    pub fn transfer(token: Address, to: Address, amount: U256) -> Call {
        let calldata = sol::Erc20::transferCall { to, amount }.abi_encode();
        Call {
            target: token,
            value: U256::ZERO,
            data: calldata.into(),
        }
    }

    async fn call<T: SolCall>(&self, params: T) -> Result<T::Return, Erc20Error> {
        let ret = self
            .endpoint
            .call(
                TransactionRequest::default()
                    .to(self.address)
                    .input(params.abi_encode().into()),
            )
            .await?;

        Ok(T::abi_decode_returns(&ret)?)
    }
}
