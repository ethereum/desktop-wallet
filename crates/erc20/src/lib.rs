use alloy_primitives::{Address, Bytes, U256};
use alloy_rpc_types_eth::TransactionRequest;
use alloy_sol_types::SolCall;
use edw_network::{NetworkEndpoint, NetworkEndpointError};
use edw_primitives::Call;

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
    #[error("{0} would refuse this transfer: a simulated transfer() returned false")]
    TransferRefused(Address),
}

impl<'a> Erc20<'a> {
    pub fn new(endpoint: &'a dyn NetworkEndpoint, address: Address) -> Self {
        Self { endpoint, address }
    }

    #[must_use]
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

    #[must_use]
    pub fn transfer(token: Address, to: Address, amount: U256) -> Call {
        let calldata = sol::Erc20::transferCall { to, amount }.abi_encode();
        Call {
            target: token,
            value: U256::ZERO,
            data: calldata.into(),
        }
    }

    /// Simulates sending `amount` from `from` to `to`,.
    ///
    /// Empty return data counts as success, as for tokens whose `transfer` returns nothing.
    pub async fn simulate_transfer(
        &self,
        from: Address,
        to: Address,
        amount: U256,
    ) -> Result<(), Erc20Error> {
        let transfer = sol::Erc20::transferCall { to, amount };
        let request = TransactionRequest::default().from(from);
        let returned = self.request(request, &transfer).await?;

        let accepted = returned.is_empty()
            || sol::Erc20::transferCall::abi_decode_returns(&returned).unwrap_or(false);
        if !accepted {
            return Err(Erc20Error::TransferRefused(self.address));
        }
        Ok(())
    }

    async fn call<T: SolCall>(&self, call: T) -> Result<T::Return, Erc20Error> {
        let returned = self.request(TransactionRequest::default(), &call).await?;
        Ok(T::abi_decode_returns(&returned)?)
    }

    /// Sends `call` to the token as `request` and returns the undecoded reply.
    async fn request<T: SolCall>(
        &self,
        request: TransactionRequest,
        call: &T,
    ) -> Result<Bytes, NetworkEndpointError> {
        self.endpoint
            .call(request.to(self.address).input(call.abi_encode().into()))
            .await
    }
}

#[cfg(test)]
mod tests {
    use alloy_sol_types::SolValue;
    use alloy_transport::mock::Asserter;
    use edw_network::test_support::mocked_provider;

    use super::*;

    async fn simulate(returned: Vec<u8>) -> Result<(), Erc20Error> {
        let asserter = Asserter::new();
        asserter.push_success(&Bytes::from(returned));
        let endpoint = mocked_provider(&asserter);
        Erc20::new(endpoint.as_ref(), Address::repeat_byte(0x11))
            .simulate_transfer(Address::ZERO, Address::repeat_byte(0x22), U256::from(1))
            .await
    }

    #[tokio::test]
    async fn a_token_that_returns_false_refuses_the_transfer() {
        let refused = simulate(false.abi_encode()).await;
        assert!(matches!(refused, Err(Erc20Error::TransferRefused(_))));
    }

    #[tokio::test]
    async fn a_token_that_returns_nothing_accepts_the_transfer() {
        simulate(Vec::new()).await.unwrap();
    }
}
