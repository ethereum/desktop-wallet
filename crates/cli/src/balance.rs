use std::{fmt, sync::Arc};

use alloy_primitives::U256;
use clap::Args;
use edw_core::{
    asset::{NATIVE_DECIMALS, format_amount},
    balance::{self, AssetTotals, VaultBalances},
    instance::{Instance, InstanceError},
    profile::ProfileRecord,
    vault::{VaultKind, VaultRecord},
};
use edw_network::NetworkEndpoint;
use edw_primitives::AssetId;
use edw_vault::{Vault, Visibility};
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

#[derive(Clone, Serialize)]
struct Asset {
    symbol: String,
    address: Option<String>,
    decimals: u8,
    #[serde(skip)]
    id: AssetId,
}

#[derive(Serialize)]
struct Amount {
    #[serde(rename = "amount")]
    base_units: String,
    formatted: String,
}

#[derive(Serialize)]
struct AssetRow {
    #[serde(flatten)]
    asset: Asset,
    public: Amount,
    private: Amount,
    total: Amount,
}

#[derive(Serialize)]
struct VaultAssetRow {
    #[serde(flatten)]
    asset: Asset,
    #[serde(flatten)]
    balance: Amount,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum VaultStatus {
    Ok,
    Unavailable,
}

/// A vault that failed to build, so its id and visibility are unknown.
struct UnbuiltVault {
    record: VaultRecord,
    error: InstanceError,
}

#[derive(Serialize)]
struct VaultRow {
    tag: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    visibility: Option<Visibility>,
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

impl Asset {
    fn native(symbol: String, chain_id: u64) -> Self {
        Self {
            symbol,
            address: None,
            decimals: NATIVE_DECIMALS,
            id: AssetId::Native { chain_id },
        }
    }

    fn amount(&self, amount: U256) -> anyhow::Result<Amount> {
        Ok(Amount {
            base_units: amount.to_string(),
            formatted: format_amount(amount, self.decimals)?,
        })
    }

    fn row(&self, totals: &AssetTotals) -> anyhow::Result<AssetRow> {
        Ok(AssetRow {
            asset: self.clone(),
            public: self.amount(totals.public)?,
            private: self.amount(totals.private)?,
            total: self.amount(totals.total())?,
        })
    }
}

impl BalanceArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let profile = self.profile.resolve(&instance, global.input()).await?;

        let erc20s = instance.profile_erc20s(&profile).await?;
        let network = instance.network();
        let chain_id = network.id.0;
        let assets: Vec<Asset> =
            std::iter::once(Asset::native(network.native_asset.clone(), chain_id))
                .chain(erc20s.into_iter().map(|erc20| Asset {
                    symbol: erc20.symbol,
                    address: Some(erc20.address.to_string()),
                    decimals: erc20.decimals,
                    id: AssetId::Erc20 {
                        chain_id,
                        address: erc20.address,
                    },
                }))
                .collect();
        let ids: Vec<AssetId> = assets.iter().map(|asset| asset.id.clone()).collect();

        let endpoint = instance.rpc().await?;
        let (built, unbuilt) = build_vaults(&instance, &profile, &endpoint).await?;
        for vault in &unbuilt {
            eprintln!(
                "Could not build {} vault: {}",
                vault.record.kind, vault.error
            );
        }
        let read = balance::read(built.iter().map(|(_, vault)| vault.as_ref()), &ids).await;
        let kinds = || built.iter().map(|(kind, _)| *kind);
        for (kind, vault) in kinds().zip(&read) {
            if let Err(error) = &vault.balances {
                eprintln!("Could not read {kind}: {error}");
            }
        }

        let vaults = self
            .detailed
            .then(|| vault_rows(&assets, kinds().zip(&read), &unbuilt))
            .transpose()?;
        let totals = balance::totals(&read, assets.len());

        BalanceReport {
            profile: ProfileSummary::new(&profile),
            complete: unbuilt.is_empty() && read.iter().all(|vault| vault.balances.is_ok()),
            assets: assets
                .iter()
                .zip(&totals)
                .map(|(asset, totals)| asset.row(totals))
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
                    row.asset.symbol.clone(),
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
                write!(f, "\n\n{}", vault.tag)?;
                if let Some(visibility) = &vault.visibility {
                    write!(f, " ({visibility})")?;
                }
                if let Some(error) = &vault.error {
                    write!(f, "\n  unavailable: {error}")?;
                    continue;
                }
                let rows: Vec<Vec<String>> = vault
                    .assets
                    .iter()
                    .map(|row| vec![row.asset.symbol.clone(), row.balance.formatted.clone()])
                    .collect();
                write_table(f, "  ", &["asset", "balance"], &rows)?;
            }
        }
        Ok(())
    }
}

/// Builds `profile`'s vaults, each beside its kind. An empty record list needs no endpoint.
async fn build_vaults(
    instance: &Instance,
    profile: &ProfileRecord,
    endpoint: &Arc<dyn NetworkEndpoint>,
) -> anyhow::Result<(Vec<(VaultKind, Box<dyn Vault>)>, Vec<UnbuiltVault>)> {
    let records = instance.vault_records(profile).await?;
    if records.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let results = instance.build_vaults(&records, endpoint).await;

    let mut built = Vec::new();
    let mut unbuilt = Vec::new();
    for (record, vault) in records.into_iter().zip(results) {
        match vault {
            Ok(vault) => built.push((record.kind, vault)),
            Err(error) => unbuilt.push(UnbuiltVault { record, error }),
        }
    }
    Ok((built, unbuilt))
}

fn vault_rows<'a>(
    assets: &[Asset],
    read: impl Iterator<Item = (VaultKind, &'a VaultBalances)>,
    unbuilt: &[UnbuiltVault],
) -> anyhow::Result<Vec<VaultRow>> {
    let mut rows = read
        .map(|(kind, vault)| {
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
                visibility: Some(vault.visibility),
                status,
                error,
                assets: rows,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    rows.extend(unbuilt.iter().map(|vault| VaultRow {
        tag: vault.record.kind.to_string(),
        visibility: None,
        status: VaultStatus::Unavailable,
        error: Some(vault.error.to_string()),
        assets: Vec::new(),
    }));
    Ok(rows)
}

fn vault_asset_rows(assets: &[Asset], balances: &[U256]) -> anyhow::Result<Vec<VaultAssetRow>> {
    assets
        .iter()
        .zip(balances)
        .map(|(asset, balance)| {
            Ok(VaultAssetRow {
                asset: asset.clone(),
                balance: asset.amount(*balance)?,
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
    use edw_vault::VaultError;

    use super::*;

    #[test]
    fn a_vault_that_failed_to_read_is_unavailable_with_its_error() {
        let read = [VaultBalances {
            visibility: Visibility::Public,
            balances: Err(VaultError::Other("unreadable".into())),
        }];
        let rows = vault_rows(
            &[Asset::native("eth".to_string(), 1)],
            [VaultKind::Address].into_iter().zip(&read),
            &[],
        )
        .unwrap();
        assert!(matches!(rows[0].status, VaultStatus::Unavailable));
        assert!(rows[0].error.is_some());
    }

    #[test]
    fn a_vault_that_failed_to_build_is_unavailable_without_a_visibility() {
        let record = VaultRecord::new(VaultKind::Address);
        let unbuilt = [UnbuiltVault {
            error: InstanceError::MissingAddress(record.id),
            record,
        }];
        let rows = vault_rows(
            &[Asset::native("eth".to_string(), 1)],
            std::iter::empty(),
            &unbuilt,
        )
        .unwrap();
        assert!(matches!(rows[0].status, VaultStatus::Unavailable));
        assert_eq!(
            (rows[0].tag.as_str(), &rows[0].visibility),
            ("address", &None)
        );
    }
}
