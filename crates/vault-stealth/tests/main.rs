use std::{collections::BTreeSet, sync::Arc};

use alloy_network::TransactionBuilder;
use alloy_primitives::Address;
use alloy_provider::Provider;
use edw_network::SimpleNetworkEndpoint;
use edw_vault_stealth::{StealthScan, StealthVault};
use kohaku_fork_kit::Fork;
use kohaku_stealth::{
    contracts::{Deployment, announce},
    scheme3::{Account, SchemeId3, StealthScheme},
};

#[tokio::test]
#[ignore = "run with `cargo test -- --ignored`"]
async fn scan_next_batch_finds_the_announced_stealth_address()
-> Result<(), Box<dyn std::error::Error>> {
    let fork = Fork::spawn().await?;
    fork.stealth().await?;
    let deployment = Deployment {
        chain_id: fork.chain_id(),
        deployed_block: 0,
        ..Deployment::ETHEREUM
    };
    let provider = fork.provider();
    let account = Account::from_secret(&[1; 32])?;
    let announcement = SchemeId3::announce_random(account.meta_address())?;
    let stealth_address = Address::from(announcement.stealth_address);
    let announce_transaction =
        announce(&deployment, &announcement).with_from(fork.signer(1)?.address());
    provider
        .send_transaction(announce_transaction)
        .await?
        .get_receipt()
        .await?;
    let scan = StealthScan {
        stealth_addresses: BTreeSet::new(),
        next_block: deployment.deployed_block,
    };
    let mut stealth_vault = StealthVault::new(
        account,
        deployment,
        Arc::new(SimpleNetworkEndpoint::new(provider)),
        scan,
    );

    stealth_vault.scan_next_batch().await?;

    assert_eq!(
        stealth_vault.scan().stealth_addresses,
        BTreeSet::from([stealth_address])
    );
    Ok(())
}
