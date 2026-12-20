use std::sync::Arc;

use alloy_network::TransactionBuilder;
use alloy_node_bindings::{Anvil, AnvilInstance};
use alloy_primitives::{Address, Bytes, U256, address};
use alloy_provider::{DynProvider, Provider, ProviderBuilder};
use alloy_rpc_types_eth::TransactionRequest;
use alloy_signer::k256::ecdsa::SigningKey;
use alloy_sol_types::{SolCall, sol};
use edw_core::{
    broadcast::{prepare_call, submit_prepared},
    call::Call,
    network::{NetworkEndpoint, SimpleNetworkEndpoint},
    safe::{MULTI_SEND_CALL_ONLY, SafeAccount, SafeError, SignerOwner},
    signer::{Signer, simple::SimpleSigner},
};

// Runtime code read from Base at these addresses.
const SAFE_SINGLETON: Address = address!("0x41675C099F32341bf84BFc5382aF534df5C7461a");
const PROXY_FACTORY: Address = address!("0x4e1DCf7AD4e460CfD30791CCC4F9c8a4f820ec67");
const SAFE_CODE: &str = include_str!("../fixtures/safe/safe_1_4_1.hex");
const PROXY_FACTORY_CODE: &str = include_str!("../fixtures/safe/safe_proxy_factory_1_4_1.hex");
const MULTI_SEND_CALL_ONLY_CODE: &str =
    include_str!("../fixtures/safe/multi_send_call_only_1_4_1.hex");

sol!(
    function setup(
        address[] owners,
        uint256 threshold,
        address to,
        bytes data,
        address fallbackHandler,
        address paymentToken,
        uint256 payment,
        address paymentReceiver
    ) external;

    function createProxyWithNonce(address singleton, bytes initializer, uint256 saltNonce)
        external
        returns (address proxy);
);

struct Chain {
    anvil: AnvilInstance,
    provider: DynProvider,
    endpoint: SimpleNetworkEndpoint,
    payer: Arc<dyn Signer>,
}

fn signer(anvil: &AnvilInstance, index: usize) -> Arc<dyn Signer> {
    Arc::new(SimpleSigner::from_key(SigningKey::from(
        anvil.keys()[index].clone(),
    )))
}

async fn chain() -> Result<Chain, Box<dyn std::error::Error>> {
    let anvil = Anvil::new().prague().spawn();
    let provider = ProviderBuilder::new()
        .connect_http(anvil.endpoint().parse()?)
        .erased();
    for (address, code) in [
        (SAFE_SINGLETON, SAFE_CODE),
        (PROXY_FACTORY, PROXY_FACTORY_CODE),
        (MULTI_SEND_CALL_ONLY, MULTI_SEND_CALL_ONLY_CODE),
    ] {
        let code: Bytes = code.trim().parse()?;
        let _: () = provider
            .raw_request("anvil_setCode".into(), (address, code))
            .await?;
    }
    Ok(Chain {
        endpoint: SimpleNetworkEndpoint::new(provider.clone()),
        payer: signer(&anvil, 0),
        provider,
        anvil,
    })
}

async fn send(chain: &Chain, call: &Call) -> Result<(), Box<dyn std::error::Error>> {
    let prepared = prepare_call(&chain.endpoint, chain.payer.address(), call).await?;
    submit_prepared(&chain.endpoint, chain.payer.clone(), prepared).await?;
    Ok(())
}

/// A funded Safe 1.4.1 with `owner` as its only owner.
async fn safe_owned_by(
    chain: &Chain,
    owner: Address,
) -> Result<SafeAccount, Box<dyn std::error::Error>> {
    let initializer = setupCall {
        owners: vec![owner],
        threshold: U256::from(1),
        to: Address::ZERO,
        data: Bytes::new(),
        fallbackHandler: Address::ZERO,
        paymentToken: Address::ZERO,
        payment: U256::ZERO,
        paymentReceiver: Address::ZERO,
    }
    .abi_encode();
    let create = createProxyWithNonceCall {
        singleton: SAFE_SINGLETON,
        initializer: initializer.into(),
        saltNonce: U256::ZERO,
    }
    .abi_encode();
    let request = TransactionRequest::default()
        .from(chain.payer.address())
        .to(PROXY_FACTORY)
        .with_input(create.clone());
    let safe = createProxyWithNonceCall::abi_decode_returns(&chain.endpoint.call(request).await?)?;
    send(chain, &Call::new(PROXY_FACTORY, create.into(), U256::ZERO)).await?;
    send(
        chain,
        &Call::new(safe, Bytes::new(), U256::from(10_u64.pow(18))),
    )
    .await?;
    Ok(SafeAccount::new(safe))
}

#[tokio::test]
#[ignore = "run with `cargo test -- --ignored`"]
async fn an_owner_approves_calls_that_another_account_sends()
-> Result<(), Box<dyn std::error::Error>> {
    let chain = chain().await?;
    let owner = SignerOwner(signer(&chain.anvil, 1));
    let safe = safe_owned_by(&chain, owner.0.address()).await?;
    let calls = [
        Call::new(Address::repeat_byte(0x41), Bytes::new(), U256::from(1_000)),
        Call::new(Address::repeat_byte(0x42), Bytes::new(), U256::from(2_000)),
    ];

    let signed = safe
        .approve(&calls, &owner, chain.payer.address(), &chain.endpoint)
        .await?;
    send(&chain, &signed.exec).await?;

    for call in &calls {
        assert_eq!(chain.provider.get_balance(call.target).await?, call.value);
    }
    assert_eq!(safe.nonce(&chain.endpoint).await?, U256::from(1));
    Ok(())
}

#[tokio::test]
#[ignore = "run with `cargo test -- --ignored`"]
async fn an_approval_by_a_non_owner_fails_before_anything_is_sent()
-> Result<(), Box<dyn std::error::Error>> {
    let chain = chain().await?;
    let safe = safe_owned_by(&chain, signer(&chain.anvil, 1).address()).await?;
    let stranger = SignerOwner(signer(&chain.anvil, 2));
    let calls = [Call::new(
        Address::repeat_byte(0x41),
        Bytes::new(),
        U256::from(1_000),
    )];

    let payer_nonce = chain
        .endpoint
        .transaction_count(chain.payer.address())
        .await?;

    let result = safe
        .approve(&calls, &stranger, chain.payer.address(), &chain.endpoint)
        .await;

    assert!(matches!(result, Err(SafeError::WouldFail(_))));
    assert_eq!(
        chain
            .endpoint
            .transaction_count(chain.payer.address())
            .await?,
        payer_nonce
    );
    Ok(())
}

#[tokio::test]
#[ignore = "run with `cargo test -- --ignored`"]
async fn only_the_sole_owner_passes_the_owner_check() -> Result<(), Box<dyn std::error::Error>> {
    let chain = chain().await?;
    let owner = signer(&chain.anvil, 1).address();
    let stranger = signer(&chain.anvil, 2).address();
    let safe = safe_owned_by(&chain, owner).await?;

    safe.check_sole_owner(owner, &chain.endpoint).await?;
    assert!(matches!(
        safe.check_sole_owner(stranger, &chain.endpoint).await,
        Err(SafeError::NotOwner { .. })
    ));
    Ok(())
}
