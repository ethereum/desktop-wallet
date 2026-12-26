#![doc = include_str!("../README.md")]

use std::{collections::BTreeSet, sync::Arc};

use alloy_primitives::{Address, U256};
use alloy_rpc_types_eth::TransactionRequest;
use alloy_sol_types::{SolCall, sol};
use edw_network::{NetworkEndpoint, NetworkEndpointError};
use edw_primitives::AssetId;
use edw_vault::{Vault, VaultError, Visibility};
use futures::TryStreamExt;
use kohaku_stealth::{
    contracts::Deployment,
    fetch::{FetchError, StreamedEventConfig, fetch_announcements},
    scan::{ScanEvent, scan_announcements},
    scheme3::{Account, StealthSchemeError},
};
use serde::{Deserialize, Serialize};

pub const BLOCKS_PER_SCAN: u64 = 50_000;

sol!(
    contract Erc20 {
        function balanceOf(address) external view returns (uint256);
    }
);

pub struct StealthVault {
    account: Account,
    deployment: Deployment,
    provider: Arc<dyn NetworkEndpoint>,
    scan: StealthScan,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StealthScan {
    pub stealth_addresses: BTreeSet<Address>,
    pub next_block: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum StealthVaultError {
    #[error("no provider")]
    NoProvider,
    #[error("building the stealth scanner: {0}")]
    Scanner(#[from] StealthSchemeError),
    #[error("fetching stealth announcements: {0}")]
    Fetch(#[from] FetchError),
    #[error("network error: {0}")]
    Network(#[from] NetworkEndpointError),
    #[error("{0} returned no valid balance")]
    NoBalance(Address),
}

impl StealthVault {
    #[must_use]
    pub fn new(
        account: Account,
        deployment: Deployment,
        provider: Arc<dyn NetworkEndpoint>,
        scan: StealthScan,
    ) -> Self {
        Self {
            account,
            deployment,
            provider,
            scan,
        }
    }

    #[must_use]
    pub fn scan(&self) -> &StealthScan {
        &self.scan
    }

    pub async fn scan_next_batch(&mut self) -> Result<(), StealthVaultError> {
        let provider = self
            .provider
            .provider()
            .ok_or(StealthVaultError::NoProvider)?;
        let scanner = self.account.scanner()?;
        let batch_last_block = self.scan.next_block + BLOCKS_PER_SCAN - 1;
        let announcements = fetch_announcements(
            &provider,
            self.deployment,
            self.scan.next_block..=batch_last_block,
            StreamedEventConfig {
                chunk_size: self.provider.event_block_range().get(),
                ..StreamedEventConfig::default()
            },
        );
        let scan_events: Vec<ScanEvent> = scan_announcements(&scanner, announcements)
            .try_collect()
            .await?;

        for scan_event in scan_events {
            match scan_event {
                ScanEvent::Match(matched) => {
                    self.scan
                        .stealth_addresses
                        .insert(matched.stealth_address());
                }
                ScanEvent::RangeScanned { range, .. } => self.scan.next_block = range.end() + 1,
            }
        }
        Ok(())
    }

    async fn amount(
        &self,
        stealth_address: Address,
        asset: &AssetId,
    ) -> Result<U256, StealthVaultError> {
        match asset {
            AssetId::Native { .. } => Ok(self.provider.balance(stealth_address).await?),
            AssetId::Erc20 { address: token, .. } => {
                self.erc20_amount(stealth_address, *token).await
            }
        }
    }

    async fn erc20_amount(
        &self,
        stealth_address: Address,
        token: Address,
    ) -> Result<U256, StealthVaultError> {
        let call = Erc20::balanceOfCall::new((stealth_address,));
        let data = self
            .provider
            .call(
                TransactionRequest::default()
                    .to(token)
                    .input(call.abi_encode().into()),
            )
            .await?;
        Erc20::balanceOfCall::abi_decode_returns(&data)
            .map_err(|_| StealthVaultError::NoBalance(token))
    }
}

#[async_trait::async_trait]
impl Vault for StealthVault {
    fn visibility(&self) -> Visibility {
        Visibility::Private
    }

    async fn balance(&self, asset: &AssetId) -> Result<U256, VaultError> {
        let mut total = U256::ZERO;
        for stealth_address in &self.scan.stealth_addresses {
            total = total.saturating_add(self.amount(*stealth_address, asset).await?);
        }
        Ok(total)
    }
}

impl StealthScan {
    #[must_use]
    pub fn new(next_block: u64) -> Self {
        Self {
            stealth_addresses: BTreeSet::new(),
            next_block,
        }
    }
}

impl From<StealthVaultError> for VaultError {
    fn from(err: StealthVaultError) -> Self {
        VaultError::Other(Box::new(err))
    }
}

#[cfg(test)]
mod tests {
    use alloy_primitives::{B256, Bytes, Log as PrimitiveLog};
    use alloy_rpc_types_eth::Log;
    use alloy_sol_types::SolEvent;
    use alloy_transport::mock::Asserter;
    use edw_network::test_support::mocked_provider;
    use kohaku_stealth::scheme3::{Announcement as StealthAnnouncement, SchemeId3, StealthScheme};

    use super::*;

    sol! {
        event Announcement(
            uint256 indexed schemeId,
            address indexed stealthAddress,
            address indexed caller,
            bytes ephemeralPubKey,
            bytes metadata
        );
    }

    const DEPLOYMENT: Deployment = Deployment {
        deployed_block: 0,
        ..Deployment::ETHEREUM
    };
    const LATEST_BLOCK: u64 = 1;

    fn build_announcement_log(announcement: &StealthAnnouncement) -> Log {
        let (stealth_address, ephemeral_public_key, metadata) =
            SchemeId3::announcement_to_bytes(announcement);
        let event = Announcement {
            schemeId: U256::from(SchemeId3::SCHEME_ID),
            stealthAddress: Address::from(stealth_address),
            caller: Address::ZERO,
            ephemeralPubKey: ephemeral_public_key.into(),
            metadata: metadata.into(),
        };
        Log {
            inner: PrimitiveLog {
                address: DEPLOYMENT.announcer,
                data: event.encode_log_data(),
            },
            block_number: Some(LATEST_BLOCK),
            block_hash: Some(B256::ZERO),
            transaction_hash: Some(B256::ZERO),
            log_index: Some(0),
            ..Log::default()
        }
    }

    fn mock_announcement_scan(asserter: &Asserter, latest_block: u64, announcement_logs: &[Log]) {
        asserter.push_success(&U256::from(DEPLOYMENT.chain_id));
        asserter.push_success(&U256::from(latest_block));
        asserter.push_success(&announcement_logs);
    }

    fn build_stealth_vault(
        account: Account,
        asserter: &Asserter,
        stealth_addresses: &[Address],
    ) -> StealthVault {
        let scan = StealthScan {
            stealth_addresses: stealth_addresses.iter().copied().collect(),
            next_block: DEPLOYMENT.deployed_block,
        };
        StealthVault::new(account, DEPLOYMENT, mocked_provider(asserter), scan)
    }

    #[tokio::test]
    async fn scan_next_batch_adds_a_repeated_announcement_once() {
        let account = Account::from_secret(&[1; 32]).unwrap();
        let announcement = SchemeId3::announce_random(account.meta_address()).unwrap();
        let stealth_address = Address::from(announcement.stealth_address);
        let asserter = Asserter::new();
        let mut stealth_vault = build_stealth_vault(account, &asserter, &[]);
        mock_announcement_scan(
            &asserter,
            LATEST_BLOCK,
            &[
                build_announcement_log(&announcement),
                build_announcement_log(&announcement),
            ],
        );

        stealth_vault.scan_next_batch().await.unwrap();

        assert_eq!(
            stealth_vault.scan.stealth_addresses,
            BTreeSet::from([stealth_address])
        );
    }

    #[tokio::test]
    async fn scan_next_batch_ignores_an_announcement_for_another_account() {
        let account = Account::from_secret(&[1; 32]).unwrap();
        let other_account = Account::from_secret(&[2; 32]).unwrap();
        let announcement = SchemeId3::announce_random(other_account.meta_address()).unwrap();
        let asserter = Asserter::new();
        let mut stealth_vault = build_stealth_vault(account, &asserter, &[]);
        mock_announcement_scan(
            &asserter,
            LATEST_BLOCK,
            &[build_announcement_log(&announcement)],
        );

        stealth_vault.scan_next_batch().await.unwrap();

        assert!(stealth_vault.scan.stealth_addresses.is_empty());
    }

    #[tokio::test]
    async fn scan_next_batch_adds_to_the_saved_stealth_addresses() {
        let account = Account::from_secret(&[1; 32]).unwrap();
        let first_announcement = SchemeId3::announce_random(account.meta_address()).unwrap();
        let first_stealth_address = Address::from(first_announcement.stealth_address);
        let second_announcement = SchemeId3::announce_random(account.meta_address()).unwrap();
        let second_stealth_address = Address::from(second_announcement.stealth_address);
        let asserter = Asserter::new();
        let mut stealth_vault = build_stealth_vault(account, &asserter, &[]);
        mock_announcement_scan(
            &asserter,
            LATEST_BLOCK,
            &[build_announcement_log(&first_announcement)],
        );
        stealth_vault.scan_next_batch().await.unwrap();
        mock_announcement_scan(
            &asserter,
            LATEST_BLOCK + 1,
            &[build_announcement_log(&second_announcement)],
        );

        stealth_vault.scan_next_batch().await.unwrap();

        assert_eq!(
            stealth_vault.scan.stealth_addresses,
            BTreeSet::from([first_stealth_address, second_stealth_address])
        );
    }

    #[tokio::test]
    async fn scan_next_batch_does_not_rescan_scanned_blocks() {
        let account = Account::from_secret(&[1; 32]).unwrap();
        let first_announcement = SchemeId3::announce_random(account.meta_address()).unwrap();
        let first_stealth_address = Address::from(first_announcement.stealth_address);
        let announcement_in_scanned_block =
            SchemeId3::announce_random(account.meta_address()).unwrap();
        let block_number_to_scan = 1;
        let asserter = Asserter::new();
        let mut stealth_vault = build_stealth_vault(account, &asserter, &[]);
        mock_announcement_scan(
            &asserter,
            block_number_to_scan,
            &[build_announcement_log(&first_announcement)],
        );
        stealth_vault.scan_next_batch().await.unwrap();
        mock_announcement_scan(
            &asserter,
            block_number_to_scan,
            &[build_announcement_log(&announcement_in_scanned_block)],
        );

        stealth_vault.scan_next_batch().await.unwrap();

        assert_eq!(
            stealth_vault.scan.stealth_addresses,
            BTreeSet::from([first_stealth_address])
        );
    }

    #[tokio::test]
    async fn balance_sums_eth_across_stealth_addresses() {
        let account = Account::from_secret(&[1; 32]).unwrap();
        let first_stealth_address = Address::repeat_byte(1);
        let second_stealth_address = Address::repeat_byte(2);
        let first_balance = U256::from(1);
        let second_balance = U256::from(2);
        let asserter = Asserter::new();
        let stealth_vault = build_stealth_vault(
            account,
            &asserter,
            &[first_stealth_address, second_stealth_address],
        );
        asserter.push_success(&first_balance);
        asserter.push_success(&second_balance);

        let total_balance = stealth_vault
            .balance(&AssetId::Native { chain_id: 1 })
            .await
            .unwrap();

        assert_eq!(total_balance, first_balance + second_balance);
    }

    #[tokio::test]
    async fn balance_sums_a_token_across_stealth_addresses() {
        let account = Account::from_secret(&[1; 32]).unwrap();
        let first_stealth_address = Address::repeat_byte(1);
        let second_stealth_address = Address::repeat_byte(2);
        let first_balance = U256::from(1);
        let second_balance = U256::from(2);
        let asserter = Asserter::new();
        let stealth_vault = build_stealth_vault(
            account,
            &asserter,
            &[first_stealth_address, second_stealth_address],
        );
        asserter.push_success(&Bytes::from(first_balance.to_be_bytes::<32>()));
        asserter.push_success(&Bytes::from(second_balance.to_be_bytes::<32>()));

        let total_balance = stealth_vault
            .balance(&AssetId::Erc20 {
                chain_id: 1,
                address: Address::repeat_byte(3),
            })
            .await
            .unwrap();

        assert_eq!(total_balance, first_balance + second_balance);
    }

    #[tokio::test]
    async fn balance_is_zero_without_stealth_addresses() {
        let account = Account::from_secret(&[1; 32]).unwrap();
        let asserter = Asserter::new();
        let stealth_vault = build_stealth_vault(account, &asserter, &[]);

        let total_balance = stealth_vault
            .balance(&AssetId::Native { chain_id: 1 })
            .await
            .unwrap();

        assert_eq!(total_balance, U256::ZERO);
    }
}
