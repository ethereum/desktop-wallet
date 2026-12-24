use std::{sync::Arc, time::Duration};

use alloy_primitives::{Address, Bytes, U256};
use alloy_provider::Provider;
use edw_executor::Executor;
use edw_executor_simple::{SimpleExecutor, SimpleExecutorError};
use edw_network::{NetworkEndpoint, SimpleNetworkEndpoint};
use edw_primitives::Call;
use edw_signer::EcdsaSigner;
use edw_signer_private_key::PrivateKeySigner;
use kohaku_fork_kit::Fork;

/// How long a test waits for a submitted call to be mined.
const MINING_TIMEOUT: Duration = Duration::from_secs(30);

#[tokio::test]
#[ignore = "run with `cargo test -- --ignored`"]
async fn test_simple_executor() -> Result<(), Box<dyn std::error::Error>> {
    let fork = Fork::spawn().await?;
    // Deploys the `Simple7702Account` impl.
    fork.entry_point().await?;
    let provider = fork.provider();
    let endpoint: Arc<dyn NetworkEndpoint> = Arc::new(SimpleNetworkEndpoint::new(provider.clone()));
    let executor_signer: Arc<dyn EcdsaSigner> = Arc::new(PrivateKeySigner::from_signing_key(
        fork.signer(1)?.credential().clone(),
    ));

    let executor = SimpleExecutor::new(executor_signer, endpoint).await?;
    let nonce_before_call = provider.get_transaction_count(executor.address()).await?;

    let target_1 = Address::from_slice(&[2; 20]);
    let target_2 = Address::from_slice(&[3; 20]);
    let value_1 = U256::from(1234);
    let value_2 = U256::from(5678);
    let prepared = executor
        .prepare(&[
            Call::new(target_1, Bytes::new(), value_1),
            Call::new(target_2, Bytes::new(), value_2),
        ])
        .await?;
    let call = executor.execute(prepared).await?;
    let receipt = executor.await_call(call, MINING_TIMEOUT).await?;

    assert!(receipt.status, "Expected the batch to succeed");

    let nonce = provider.get_transaction_count(executor.address()).await?;
    assert_eq!(
        nonce,
        nonce_before_call + 2,
        "Expected the first call to use one nonce for the transaction and one for its authorization"
    );
    assert_eq!(
        value_1,
        provider.get_balance(target_1).await?,
        "Expected target_1 address to receive the value sent"
    );
    assert_eq!(
        value_2,
        provider.get_balance(target_2).await?,
        "Expected target_2 address to receive the value sent"
    );

    assert!(
        !provider.get_code_at(executor.address()).await?.is_empty(),
        "Expected the first call to delegate the account"
    );

    Ok(())
}

#[tokio::test]
#[ignore = "run with `cargo test -- --ignored`"]
async fn unaffordable_batch_reports_fee() -> Result<(), Box<dyn std::error::Error>> {
    let fork = Fork::spawn().await?;
    fork.entry_point().await?;
    let endpoint: Arc<dyn NetworkEndpoint> = Arc::new(SimpleNetworkEndpoint::new(fork.provider()));
    let signer: Arc<dyn EcdsaSigner> = Arc::new(PrivateKeySigner::from_signing_key(
        fork.signer(1)?.credential().clone(),
    ));
    let balance = U256::from(1_000_000_000_000_000_000_u64);
    fork.fund(signer.address(), balance).await?;

    let executor = SimpleExecutor::new(signer, endpoint).await?;
    let prepared = executor
        .prepare(&[Call::new(Address::repeat_byte(2), Bytes::new(), balance)])
        .await?;

    assert!(!prepared.fee.max.is_zero());
    Ok(())
}

#[tokio::test]
#[ignore = "run with `cargo test -- --ignored`"]
async fn network_without_implementation_errors() -> Result<(), Box<dyn std::error::Error>> {
    let fork = Fork::spawn().await?;
    let endpoint: Arc<dyn NetworkEndpoint> = Arc::new(SimpleNetworkEndpoint::new(fork.provider()));
    let signer: Arc<dyn EcdsaSigner> = Arc::new(PrivateKeySigner::from_signing_key(
        fork.signer(1)?.credential().clone(),
    ));

    let refused = SimpleExecutor::new(signer, endpoint).await;

    assert!(matches!(
        refused,
        Err(SimpleExecutorError::MissingImplementation(_))
    ));
    Ok(())
}
