use std::fmt;

use alloy_primitives::U256;
use clap::Args;
use edw_core::{
    asset::Asset,
    balance::{self, AssetTotals, VaultBalances},
    vault::ProfileVault,
};
use edw_primitives::AssetId;
use edw_vault::Visibility;
use serde::Serialize;

use crate::{
    GlobalArgs,
    profile::{ProfileArg, ProfileSummary},
    report::Report,
};

#[derive(Args, Debug)]
pub struct BalanceArgs {
    #[command(flatten)]
    profile: ProfileArg,
    /// Also list each vault's balance.
    #[arg(long)]
    detailed: bool,
}

#[derive(Serialize)]
struct Amount {
    #[serde(rename = "amount")]
    base_units: String,
    formatted: String,
}

#[derive(Serialize)]
struct AssetRow {
    asset: Asset,
    public: Amount,
    private: Amount,
    total: Amount,
}

#[derive(Serialize)]
struct VaultAssetRow {
    asset: Asset,
    balance: Amount,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum VaultStatus {
    Ok,
    Unavailable,
}

#[derive(Serialize)]
struct VaultRow {
    tag: String,
    visibility: Visibility,
    status: VaultStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    assets: Vec<VaultAssetRow>,
}

#[derive(Serialize)]
struct BalanceReport {
    profile: ProfileSummary,
    complete: bool,
    assets: Vec<AssetRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    vaults: Option<Vec<VaultRow>>,
}

impl Amount {
    fn new(asset: &Asset, amount: U256) -> anyhow::Result<Self> {
        Ok(Self {
            base_units: amount.to_string(),
            formatted: asset.format_amount(amount)?,
        })
    }
}

impl AssetRow {
    fn new(asset: &Asset, totals: &AssetTotals) -> anyhow::Result<Self> {
        Ok(Self {
            asset: asset.clone(),
            public: Amount::new(asset, totals.public)?,
            private: Amount::new(asset, totals.private)?,
            total: Amount::new(asset, totals.total())?,
        })
    }
}

impl BalanceArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let profile = self.profile.resolve(&instance, global.input()).await?;

        let assets = instance.profile_assets(&profile).await?;
        let ids: Vec<AssetId> = assets.iter().map(Asset::id).collect();

        // TODO: Sync and display stealth address vault balances
        let vaults: Vec<ProfileVault> = instance
            .address_vaults(&profile)
            .await?
            .into_iter()
            .map(ProfileVault::from)
            .collect();
        let read = balance::read(vaults.iter().map(ProfileVault::as_vault), &ids).await;
        for (vault, read) in vaults.iter().zip(&read) {
            if let Err(error) = &read.balances {
                eprintln!("Could not read {vault}: {error}");
            }
        }

        let vaults = self
            .detailed
            .then(|| vault_rows(&assets, vaults.iter().zip(&read)))
            .transpose()?;
        let totals = balance::totals(&read, assets.len());

        BalanceReport {
            profile: ProfileSummary::new(&profile),
            complete: read.iter().all(|vault| vault.balances.is_ok()),
            assets: assets
                .iter()
                .zip(&totals)
                .map(|(asset, totals)| AssetRow::new(asset, totals))
                .collect::<anyhow::Result<_>>()?,
            vaults,
        }
        .emit(global.mode())
    }
}

impl Report for BalanceReport {
    const KIND: &'static str = "edw/balance";
    const VERSION: u32 = 5;
}

impl fmt::Display for BalanceReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Balance of {}", self.profile)?;
        let rows: Vec<Vec<String>> = self
            .assets
            .iter()
            .map(|row| {
                vec![
                    row.asset.metadata().symbol.to_string(),
                    row.public.formatted.clone(),
                    row.private.formatted.clone(),
                    row.total.formatted.clone(),
                ]
            })
            .collect();
        write_table(f, "", &["asset", "public", "private", "total"], &rows)?;
        if !self.complete {
            write!(f, "\n\nTotals leave out holdings that could not be read.")?;
        }

        if let Some(vaults) = &self.vaults {
            if vaults.is_empty() {
                write!(f, "\n\nNo vaults.")?;
            }
            for vault in vaults {
                write!(f, "\n\n{} ({})", vault.tag, vault.visibility)?;
                if let Some(error) = &vault.error {
                    write!(f, "\n  unavailable: {error}")?;
                    continue;
                }
                let rows: Vec<Vec<String>> = vault
                    .assets
                    .iter()
                    .map(|row| {
                        vec![
                            row.asset.metadata().symbol.to_string(),
                            row.balance.formatted.clone(),
                        ]
                    })
                    .collect();
                write_table(f, "  ", &["asset", "balance"], &rows)?;
            }
        }
        Ok(())
    }
}

fn vault_rows<'a>(
    assets: &[Asset],
    read: impl Iterator<Item = (impl fmt::Display, &'a VaultBalances)>,
) -> anyhow::Result<Vec<VaultRow>> {
    read.map(|(kind, vault)| {
        let (status, error, rows) = match &vault.balances {
            Ok(balances) => (VaultStatus::Ok, None, vault_asset_rows(assets, balances)?),
            Err(error) => (
                VaultStatus::Unavailable,
                Some(error.to_string()),
                Vec::new(),
            ),
        };
        Ok(VaultRow {
            tag: kind.to_string(),
            visibility: vault.visibility,
            status,
            error,
            assets: rows,
        })
    })
    .collect()
}

fn vault_asset_rows(assets: &[Asset], balances: &[U256]) -> anyhow::Result<Vec<VaultAssetRow>> {
    assets
        .iter()
        .zip(balances)
        .map(|(asset, balance)| {
            Ok(VaultAssetRow {
                asset: asset.clone(),
                balance: Amount::new(asset, *balance)?,
            })
        })
        .collect()
}

fn write_table(
    f: &mut fmt::Formatter<'_>,
    indent: &str,
    header: &[&str],
    rows: &[Vec<String>],
) -> fmt::Result {
    let header: Vec<String> = header.iter().map(ToString::to_string).collect();
    let mut widths: Vec<usize> = header.iter().map(String::len).collect();
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.len());
        }
    }
    for row in std::iter::once(&header).chain(rows) {
        let cells: Vec<String> = row
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        write!(f, "\n{indent}{}", cells.join("  ").trim_end())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use edw_primitives::NetworkId;
    use edw_vault::VaultError;

    use super::*;

    #[test]
    fn a_vault_that_failed_to_read_is_unavailable_with_its_error() {
        let read = [VaultBalances {
            visibility: Visibility::Public,
            balances: Err(VaultError::Other("unreadable".into())),
        }];
        let rows = vault_rows(
            &Asset::default_assets(NetworkId::MAINNET),
            ["address"].into_iter().zip(&read),
        )
        .unwrap();
        assert!(matches!(rows[0].status, VaultStatus::Unavailable));
        assert!(rows[0].error.is_some());
    }
}
