//! logic for stealth addresses

use alloy_primitives::{Address, U256};
use kohaku_stealth::{
    contracts::{Deployment, announce, register_keys},
    provider::{ContractError, StealthProviderExt},
    scheme3::{Announcement, MetaAddress, SchemeId3, StealthScheme, StealthSchemeError},
};

use crate::{
    call::Call,
    network::{Network, NetworkEndpoint},
};

#[derive(Debug, thiserror::Error)]
pub enum StealthError {
    #[error("no provider")]
    NoProvider,
    #[error("{0} has no stealth meta address registered")]
    NotRegistered(Address),
    #[error("reading the stealth registry: {0}")]
    Contract(#[from] ContractError),
    #[error("generating a stealth address: {0}")]
    StealthScheme(#[from] StealthSchemeError),
}

/// kohaku's stealth contract deployment for `network`, or `None` where none is known.
#[must_use]
pub fn deployment(network: &Network) -> Option<Deployment> {
    [Deployment::ETHEREUM, Deployment::SEPOLIA]
        .into_iter()
        .find(|deployment| deployment.chain_id == network.id.0)
}

/// returns the meta stealth address for the specified registrant
///
/// # Errors
/// [`StealthError::NoProvider`] when there is no provider on the network endpoint
/// [`StealthError::NotRegistered`] when `registrant` has no meta address, and
/// [`StealthError::Contract`] when the resolution call to the contract fails.
pub async fn get_registered_meta_address(
    network_endpoint: &dyn NetworkEndpoint,
    deployment: &Deployment,
    registrant: Address,
) -> Result<MetaAddress, StealthError> {
    let provider = network_endpoint
        .provider()
        .ok_or(StealthError::NoProvider)?;
    provider
        .resolve_meta_address(deployment, registrant)
        .await?
        .ok_or(StealthError::NotRegistered(registrant))
}

/// The registry call that publishes `meta_address` for the account that sends it.
#[must_use]
pub fn register_keys_call(deployment: &Deployment, meta_address: &MetaAddress) -> Call {
    let transaction_request = register_keys(deployment, meta_address);
    Call::new(
        deployment.registry,
        transaction_request.input.into_input().unwrap_or_default(),
        U256::ZERO,
    )
}

/// An announcement of a stealth address for `meta_address`, new for every call.
///
/// # Errors
/// [`StealthError::StealthScheme`] when the stealth address cannot be generated.
pub fn new_announcement(meta_address: &MetaAddress) -> Result<Announcement, StealthError> {
    Ok(SchemeId3::announce_random(meta_address)?)
}

/// The announcer call that publishes `announcement`.
#[must_use]
pub fn announce_call(deployment: &Deployment, announcement: &Announcement) -> Call {
    let transaction_request = announce(deployment, announcement);
    Call::new(
        deployment.announcer,
        transaction_request.input.into_input().unwrap_or_default(),
        U256::ZERO,
    )
}

#[cfg(test)]
mod tests {
    use alloy_primitives::Bytes;
    use alloy_sol_types::SolValue;
    use alloy_transport::mock::Asserter;
    use kohaku_stealth::scheme3::Account;

    use super::*;
    use crate::{network::NetworkPreset, test_support::mocked_provider};

    const REGISTRANT: Address = Address::repeat_byte(0x11);

    #[test]
    fn deployment_returns_ethereum_for_mainnet() {
        let network = NetworkPreset::Mainnet.network();

        let deployment = deployment(&network);

        assert_eq!(deployment, Some(Deployment::ETHEREUM));
    }

    #[test]
    fn deployment_returns_sepolia_for_sepolia() {
        let network = NetworkPreset::Sepolia.network();

        let deployment = deployment(&network);

        assert_eq!(deployment, Some(Deployment::SEPOLIA));
    }

    #[test]
    fn deployment_returns_none_for_a_network_without_one() {
        let network = NetworkPreset::Local.network();

        let deployment = deployment(&network);

        assert_eq!(deployment, None);
    }

    #[tokio::test]
    async fn get_registered_meta_address_returns_the_registered_meta_address() {
        let account = Account::from_secret(&[1; 32]).unwrap();
        let expected_meta_address_bytes = SchemeId3::meta_to_bytes(account.meta_address());
        let asserter = Asserter::new();
        asserter.push_success(&"0x1");
        asserter.push_success(&Bytes::from(
            (Bytes::from(expected_meta_address_bytes.clone()),).abi_encode_params(),
        ));
        let network_endpoint = mocked_provider(&asserter);

        let meta_address = get_registered_meta_address(
            network_endpoint.as_ref(),
            &Deployment::ETHEREUM,
            REGISTRANT,
        )
        .await
        .unwrap();

        assert_eq!(
            SchemeId3::meta_to_bytes(&meta_address),
            expected_meta_address_bytes
        );
    }

    #[tokio::test]
    async fn get_registered_meta_address_returns_error_when_registrant_has_none() {
        let asserter = Asserter::new();
        asserter.push_success(&"0x1");
        asserter.push_success(&Bytes::from((Bytes::new(),).abi_encode_params()));
        let network_endpoint = mocked_provider(&asserter);

        let meta_address_result = get_registered_meta_address(
            network_endpoint.as_ref(),
            &Deployment::ETHEREUM,
            REGISTRANT,
        )
        .await;

        assert!(matches!(
            meta_address_result,
            Err(StealthError::NotRegistered(REGISTRANT))
        ));
    }

    #[test]
    fn register_keys_call_calls_register_keys_on_the_registry() {
        let account = Account::from_secret(&[1; 32]).unwrap();
        let expected_data = register_keys(&Deployment::ETHEREUM, account.meta_address())
            .input
            .into_input()
            .unwrap();

        let register_keys_call = register_keys_call(&Deployment::ETHEREUM, account.meta_address());

        assert_eq!(
            register_keys_call,
            Call::new(Deployment::ETHEREUM.registry, expected_data, U256::ZERO)
        );
    }

    #[test]
    fn announce_call_calls_announce_on_the_announcer() {
        let account = Account::from_secret(&[1; 32]).unwrap();
        let announcement = new_announcement(account.meta_address()).unwrap();
        let expected_data = announce(&Deployment::ETHEREUM, &announcement)
            .input
            .into_input()
            .unwrap();

        let announce_call = announce_call(&Deployment::ETHEREUM, &announcement);

        assert_eq!(
            announce_call,
            Call::new(Deployment::ETHEREUM.announcer, expected_data, U256::ZERO)
        );
    }

    #[test]
    fn new_announcement_returns_a_different_stealth_address_each_call() {
        let account = Account::from_secret(&[1; 32]).unwrap();

        let first_announcement = new_announcement(account.meta_address()).unwrap();
        let second_announcement = new_announcement(account.meta_address()).unwrap();

        assert_ne!(
            first_announcement.stealth_address,
            second_announcement.stealth_address
        );
    }
}
