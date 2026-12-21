use std::sync::Arc;

use alloy_primitives::{Address, Bytes, U256};
use alloy_provider::Provider;
use edw_core::{
    broadcast::{prepare_call, submit_prepared, submit_user_operation},
    mnemonic::Mnemonic,
    stealth::{announce_call, get_registered_meta_address, new_announcement, register_keys_call},
    user_operation::SIMPLE_7702_DELEGATE,
};
use edw_network::SimpleNetworkEndpoint;
use edw_primitives::Call;
use edw_signer_private_key::PrivateKeySigner;
use futures::TryStreamExt;
use kohaku_fork_kit::Fork;
use kohaku_stealth::{
    contracts::Deployment,
    fetch::{StreamedEventConfig, fetch_announcements},
    scan::{ScanEvent, scan_announcements},
    scheme3::{Account, SchemeId3, StealthScheme},
};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

#[tokio::test]
#[ignore = "run with `cargo test -- --ignored`"]
async fn register_keys_call_registers_the_meta_address_against_its_sender()
-> Result<(), Box<dyn std::error::Error>> {
    let fork = Fork::spawn().await?;
    fork.stealth().await?;
    let deployment = Deployment {
        chain_id: fork.chain_id(),
        deployed_block: 0,
        ..Deployment::ETHEREUM
    };
    let network_endpoint = SimpleNetworkEndpoint::new(fork.provider());
    let meta_address = Mnemonic::parse(PHRASE)?.stealth_meta_address_scheme_3(0)?;
    let registrant = fork.signer(1)?;
    let prepared_transaction = prepare_call(
        &network_endpoint,
        registrant.address(),
        &register_keys_call(&deployment, &meta_address),
    )
    .await?;

    submit_prepared(
        &network_endpoint,
        Arc::new(PrivateKeySigner::from_signing_key(
            registrant.credential().clone(),
        )),
        prepared_transaction,
    )
    .await?;

    let registered_meta_address =
        get_registered_meta_address(&network_endpoint, &deployment, registrant.address()).await?;
    assert_eq!(
        SchemeId3::meta_to_bytes(&registered_meta_address),
        SchemeId3::meta_to_bytes(&meta_address)
    );
    Ok(())
}

#[tokio::test]
#[ignore = "run with alto on PATH and `cargo test -- --ignored`"]
async fn announce_call_and_payment_in_one_user_operation_reach_the_recipient()
-> Result<(), Box<dyn std::error::Error>> {
    let fork = Fork::spawn().await?;
    fork.stealth().await?;
    let deployment = Deployment {
        chain_id: fork.chain_id(),
        deployed_block: 0,
        ..Deployment::ETHEREUM
    };
    let provider = fork.provider();
    let network_endpoint = SimpleNetworkEndpoint::new(provider.clone());
    let bundler_urls = vec![fork.alto().await?.url().as_str().parse()?];
    let secret = Mnemonic::parse(PHRASE)?.stealth_secret_scheme_3(0)?;
    let recipient = Account::from_secret(&secret)?;
    let sender = PrivateKeySigner::from_signing_key(fork.signer(1)?.credential().clone());
    let amount = U256::from(10_u64.pow(16));
    let announcement = new_announcement(recipient.meta_address())?;
    let stealth_address = Address::from(announcement.stealth_address);
    let calls = [
        announce_call(&deployment, &announcement),
        Call::new(stealth_address, Bytes::new(), amount),
    ];

    submit_user_operation(
        &network_endpoint,
        &sender,
        SIMPLE_7702_DELEGATE,
        &calls,
        &bundler_urls,
    )
    .await?;

    assert_eq!(provider.get_balance(stealth_address).await?, amount);
    let scanner = recipient.scanner()?;
    let scan_events: Vec<_> = scan_announcements(
        &scanner,
        fetch_announcements(
            &provider,
            deployment,
            0..=u64::MAX,
            StreamedEventConfig::default(),
        ),
    )
    .try_collect()
    .await?;
    let found_stealth_addresses: Vec<_> = scan_events
        .iter()
        .filter_map(|scan_event| match scan_event {
            ScanEvent::Match(matched_stealth_address) => {
                Some(matched_stealth_address.stealth_address())
            }
            ScanEvent::RangeScanned { .. } => None,
        })
        .collect();
    assert_eq!(found_stealth_addresses, vec![stealth_address]);
    Ok(())
}
