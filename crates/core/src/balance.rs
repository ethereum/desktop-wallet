//! Balances held across a profile's vaults.

use alloy_primitives::U256;
use edw_primitives::AssetId;
use edw_vault::{Vault, VaultError, Visibility};
use futures::future::{join_all, try_join_all};

/// One vault's balance of each asset, in the order of the assets passed to [`read`].
#[derive(Debug)]
pub struct VaultBalances {
    pub visibility: Visibility,
    pub balances: Result<Vec<U256>, VaultError>,
}

/// One asset's holdings across the vaults that could be read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AssetTotals {
    pub public: U256,
    pub private: U256,
}

impl AssetTotals {
    #[must_use]
    pub fn total(&self) -> U256 {
        self.public.saturating_add(self.private)
    }
}

/// Reads every vault's balance of every asset, all concurrently. The result keeps the order of
/// `vaults`.
///
/// A vault fails as a whole if any one of its assets fails to read. It keeps that error, and
/// does not stop the others being read.
pub async fn read<'a>(
    vaults: impl IntoIterator<Item = &'a dyn Vault>,
    assets: &[AssetId],
) -> Vec<VaultBalances> {
    join_all(vaults.into_iter().map(|vault| async move {
        VaultBalances {
            visibility: vault.visibility(),
            balances: try_join_all(assets.iter().map(|asset| vault.balance(asset))).await,
        }
    }))
    .await
}

/// The totals of each of `asset_count` assets across the vaults that were read; zero for each
/// when there are none.
///
/// Balances are matched to assets by position, so every vault must have been read with the same
/// assets in the same order.
#[must_use]
pub fn totals(vaults: &[VaultBalances], asset_count: usize) -> Vec<AssetTotals> {
    let mut totals = vec![AssetTotals::default(); asset_count];
    for vault in vaults {
        let Ok(balances) = &vault.balances else {
            continue;
        };
        for (totals, balance) in totals.iter_mut().zip(balances) {
            let side = match vault.visibility {
                Visibility::Public => &mut totals.public,
                Visibility::Private => &mut totals.private,
            };
            *side = side.saturating_add(*balance);
        }
    }
    totals
}

#[cfg(test)]
mod tests {
    use alloy_primitives::{Address, U256, address};

    use super::*;

    const TOKEN: Address = address!("0x00000000000000000000000000000000000000aa");

    struct FixedVault {
        native: u64,
        token: u64,
    }

    struct FailingVault;

    #[async_trait::async_trait]
    impl Vault for FixedVault {
        fn visibility(&self) -> Visibility {
            Visibility::Public
        }

        async fn balance(&self, asset: &AssetId) -> Result<U256, VaultError> {
            Ok(U256::from(match asset {
                AssetId::Native { .. } => self.native,
                AssetId::Erc20 { .. } => self.token,
            }))
        }
    }

    #[async_trait::async_trait]
    impl Vault for FailingVault {
        fn visibility(&self) -> Visibility {
            Visibility::Public
        }

        async fn balance(&self, _asset: &AssetId) -> Result<U256, VaultError> {
            Err(VaultError::Other("unreadable".into()))
        }
    }

    fn amount(amount: u64) -> U256 {
        U256::from(amount)
    }

    /// Both visibilities together, without [`AssetTotals::total`].
    fn held(totals: &AssetTotals) -> U256 {
        totals.public.saturating_add(totals.private)
    }

    fn read_vault(
        visibility: Visibility,
        balances: Result<Vec<U256>, VaultError>,
    ) -> VaultBalances {
        VaultBalances {
            visibility,
            balances,
        }
    }

    #[tokio::test]
    async fn read_keeps_the_order_of_the_assets() {
        let vaults: [Box<dyn Vault>; 1] = [Box::new(FixedVault {
            native: 1,
            token: 2,
        })];
        let read = read(
            vaults.iter().map(AsRef::as_ref),
            &[
                AssetId::Erc20 {
                    chain_id: 1,
                    address: TOKEN,
                },
                AssetId::Native { chain_id: 1 },
            ],
        )
        .await;
        assert_eq!(read[0].balances.as_ref().unwrap(), &[amount(2), amount(1)]);
    }

    #[tokio::test]
    async fn read_reads_the_other_vaults_when_one_fails() {
        let vaults: [Box<dyn Vault>; 2] = [
            Box::new(FailingVault),
            Box::new(FixedVault {
                native: 1,
                token: 2,
            }),
        ];
        let read = read(
            vaults.iter().map(AsRef::as_ref),
            &[AssetId::Native { chain_id: 1 }],
        )
        .await;
        assert!(read[0].balances.is_err());
        assert_eq!(read[1].balances.as_ref().unwrap(), &[amount(1)]);
    }

    #[test]
    fn totals_sum_each_asset_across_vaults() {
        let vaults = [
            read_vault(Visibility::Public, Ok(vec![amount(1), amount(10)])),
            read_vault(Visibility::Public, Ok(vec![amount(2), amount(20)])),
        ];
        let held: Vec<U256> = totals(&vaults, 2).iter().map(held).collect();
        assert_eq!(held, [amount(3), amount(30)]);
    }

    #[test]
    fn totals_keep_public_and_private_apart() {
        let vaults = [
            read_vault(Visibility::Public, Ok(vec![amount(1)])),
            read_vault(Visibility::Private, Ok(vec![amount(2)])),
        ];
        assert_eq!(
            totals(&vaults, 1),
            [AssetTotals {
                public: amount(1),
                private: amount(2),
            }]
        );
    }

    #[test]
    fn totals_leave_out_a_vault_that_failed() {
        let vaults = [
            read_vault(
                Visibility::Public,
                Err(VaultError::Other("unreadable".into())),
            ),
            read_vault(Visibility::Public, Ok(vec![amount(1)])),
        ];
        assert_eq!(held(&totals(&vaults, 1)[0]), amount(1));
    }

    #[test]
    fn the_total_includes_private_holdings() {
        let totals = AssetTotals {
            public: amount(1),
            private: amount(2),
        };
        assert_eq!(totals.total(), amount(3));
    }

    #[test]
    fn no_vaults_total_zero() {
        assert_eq!(totals(&[], 2), [AssetTotals::default(); 2]);
    }
}
