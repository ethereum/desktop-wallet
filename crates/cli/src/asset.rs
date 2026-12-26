use std::fmt;

use clap::{Args, Subcommand};
use edw_core::asset::Asset;
use edw_primitives::AssetId;
use serde::Serialize;

use crate::{
    GlobalArgs, failure,
    profile::ProfileArg,
    report::Report,
    spend::{parse_address, shaped_like_address},
};

#[derive(Subcommand)]
pub enum Command {
    /// Lists the assets a profile tracks.
    List(ListArgs),
    /// Tracks an ERC-20.
    Add(AssetArgs),
    /// Stops tracking an ERC-20, which hides its public balance.
    Remove(AssetArgs),
}

#[derive(Args, Debug)]
pub struct ListArgs {
    #[command(flatten)]
    profile: ProfileArg,
}

#[derive(Args, Debug)]
pub struct AssetArgs {
    /// A symbol or the token's address. A token this wallet has not seen needs its address.
    asset: String,
    #[command(flatten)]
    profile: ProfileArg,
}

#[derive(Serialize)]
struct ListReport {
    assets: Vec<Asset>,
}

#[derive(Serialize)]
struct ChangeReport {
    action: &'static str,
    asset: Asset,
}

impl fmt::Display for ListReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.assets.is_empty() {
            return write!(f, "no assets");
        }
        for (index, asset) in self.assets.iter().enumerate() {
            if index > 0 {
                writeln!(f)?;
            }
            write!(f, "{asset}")?;
        }
        Ok(())
    }
}

impl Report for ListReport {
    const KIND: &'static str = "edw/asset-list";
    const VERSION: u32 = 1;
}

impl fmt::Display for ChangeReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.action, self.asset)
    }
}

impl Report for ChangeReport {
    const KIND: &'static str = "edw/asset";
    const VERSION: u32 = 2;
}

impl Command {
    pub async fn run(&self, global: &GlobalArgs) -> anyhow::Result<()> {
        match self {
            Self::List(args) => list(global, args).await,
            Self::Add(args) => add(global, args).await,
            Self::Remove(args) => remove(global, args).await,
        }
    }
}

async fn list(global: &GlobalArgs, args: &ListArgs) -> anyhow::Result<()> {
    let instance = global.open().await?;
    let profile = args.profile.resolve(&instance, global.input()).await?;
    ListReport {
        assets: instance.profile_assets(&profile).await?,
    }
    .emit(global.mode())
}

async fn add(global: &GlobalArgs, args: &AssetArgs) -> anyhow::Result<()> {
    let instance = global.open().await?;
    let profile = args.profile.resolve(&instance, global.input()).await?;
    let id = if shaped_like_address(&args.asset) {
        AssetId::erc20(instance.network().id.0, parse_address(&args.asset)?)
    } else {
        find_asset(&args.asset, &instance.assets().await?)?
            .ok_or_else(|| {
                failure::usage(format!(
                    "this wallet knows no asset called {}; pass its address",
                    args.asset
                ))
            })?
            .id()
    };
    let asset = instance.track_asset(&profile, id).await?;
    ChangeReport {
        action: "tracking",
        asset,
    }
    .emit(global.mode())
}

async fn remove(global: &GlobalArgs, args: &AssetArgs) -> anyhow::Result<()> {
    let instance = global.open().await?;
    let profile = args.profile.resolve(&instance, global.input()).await?;
    let tracked = instance.profile_assets(&profile).await?;
    let asset = find_asset(&args.asset, &tracked)?.ok_or_else(|| {
        failure::usage(format!(
            "{} is not an asset this profile tracks; see `edw asset list`",
            args.asset
        ))
    })?;
    instance.untrack_asset(&profile, asset.id()).await?;
    ChangeReport {
        action: "stopped tracking",
        asset: asset.clone(),
    }
    .emit(global.mode())
}

/// The asset in `assets` that `selector` names, by address or by symbol, or `None` when there is
/// no such asset.
///
/// The native asset's symbol always names the native asset, whatever a token calls itself.
///
/// # Errors
///
/// Fails on a malformed address, and when several tokens share the symbol.
pub fn find_asset<'a>(selector: &str, assets: &'a [Asset]) -> anyhow::Result<Option<&'a Asset>> {
    if shaped_like_address(selector) {
        let address = parse_address(selector)?;
        return Ok(assets
            .iter()
            .find(|asset| asset.id().address() == Some(address)));
    }

    let matches: Vec<&Asset> = assets
        .iter()
        .filter(|asset| asset.metadata().symbol.eq_ignore_ascii_case(selector))
        .collect();
    if let Some(native) = matches.iter().find(|asset| asset.id().address().is_none()) {
        return Ok(Some(native));
    }
    match matches.as_slice() {
        [] => Ok(None),
        [only] => Ok(Some(only)),
        several => Err(failure::usage(format!(
            "several ERC-20s are called {selector}; pass one address: {}",
            several
                .iter()
                .filter_map(|asset| asset.id().address())
                .map(|address| address.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use alloy_primitives::Address;
    use edw_primitives::AssetMetadata;

    use super::*;

    fn token(byte: u8, symbol: &str) -> Asset {
        Asset::new(
            AssetId::erc20(1, Address::repeat_byte(byte)),
            AssetMetadata::new(symbol.to_string(), symbol.to_string(), 18),
        )
    }

    #[test]
    fn a_symbol_resolves_only_when_it_names_one_token() {
        let assets = [
            token(1, "DAI"),
            token(2, "USDC"),
            token(3, "FOO"),
            token(4, "FOO"),
        ];
        assert_eq!(find_asset("dai", &assets).unwrap(), Some(&assets[0]));
        assert_eq!(find_asset("BAR", &assets).unwrap(), None);
        assert!(find_asset("FOO", &assets).is_err());
    }

    #[test]
    fn a_token_cannot_take_the_native_symbol() {
        let native = Asset::new(AssetId::native(1), AssetMetadata::new("Ether", "ETH", 18));
        let assets = [token(1, "ETH"), native];
        assert_eq!(find_asset("eth", &assets).unwrap(), Some(&assets[1]));
    }
}
