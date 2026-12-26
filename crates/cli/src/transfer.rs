use std::{fmt, sync::Arc};

use alloy_primitives::{Address, U256};
use clap::Args;
use edw_core::{
    asset::{Asset, format_eth},
    derived_address::DerivedAddress,
    external_signer::ExternalSignerRecord,
    instance::Instance,
    profile::ProfileRecord,
    recipient::{
        META_ADDRESS_PREFIX, Recipient, RecipientError, ResolvedRecipient,
        decode_meta_stealth_address_scheme_3,
    },
    stealth::{announce_call, deployment, get_registered_meta_address, new_announcement},
};
use edw_erc20::Erc20;
use edw_network::NetworkEndpoint;
use edw_primitives::Call;
use edw_vault::Vault;
use edw_vault_address::AddressVault;
use serde::Serialize;

use crate::{
    GlobalArgs,
    asset::find_asset,
    failure,
    input::{Choice, Input},
    profile::ProfileArg,
    report::Report,
    spend::{
        Consent, account_from, confirm, connect_seed_device, declined, ensure_phrase, mnemonic,
        parse_address, send,
    },
};

#[derive(Args, Debug)]
pub struct TransferArgs {
    /// An index, or a `0x` address of one.
    #[arg(long)]
    from: Option<String>,
    /// An address, an ENS name, or a stealth meta address.
    #[arg(long)]
    to: Option<String>,
    /// Transfer to a stealth address via querying the meta stealth address that `--to` is the registrant for.
    #[arg(long)]
    stealth: bool,
    /// In the asset's own units, for example `1.5`.
    #[arg(long)]
    amount: Option<String>,
    /// ETH, or a tracked ERC-20 by symbol or address. Picked at a terminal, else ETH.
    #[arg(long)]
    asset: Option<String>,
    #[command(flatten)]
    profile: ProfileArg,
    /// Print the calls and their fee estimate, then stop without sending.
    #[arg(long)]
    dry_run: bool,
    #[command(flatten)]
    consent: Consent,
}

#[derive(Serialize)]
struct TransferReport {
    dry_run: bool,
    from: String,
    from_index: Option<u32>,
    to: String,
    to_name: Option<String>,
    amount: String,
    asset: String,
    token: Option<String>,
    unsigned: Option<Vec<UnsignedLines>>,
    fee: Option<String>,
    max_fee: Option<String>,
    transaction: Option<String>,
}

#[derive(Serialize)]
struct UnsignedLines {
    target: String,
    value: String,
    data: String,
}

struct Plan<'a> {
    global: &'a GlobalArgs,
    args: &'a TransferArgs,
    instance: &'a Instance,
    input: Input,
    profile: &'a ProfileRecord,
    endpoint: Arc<dyn NetworkEndpoint>,
    asset: Asset,
    amount: U256,
    to: ResolvedRecipient,
    announce_call: Option<Call>,
}

impl Report for TransferReport {
    const KIND: &'static str = "edw/transfer";
    const VERSION: u32 = 6;
}

impl fmt::Display for TransferReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.dry_run {
            writeln!(f, "dry run: nothing was sent")?;
        }
        match self.from_index {
            Some(index) => writeln!(f, "from {index} {}", self.from)?,
            None => writeln!(f, "from {}", self.from)?,
        }
        match &self.to_name {
            Some(name) => writeln!(f, "to {name} {}", self.to)?,
            None => writeln!(f, "to {}", self.to)?,
        }
        writeln!(f, "amount {} {}", self.amount, self.asset)?;
        if let Some(token) = &self.token {
            writeln!(f, "token {token}")?;
        }
        for unsigned in self.unsigned.iter().flatten() {
            writeln!(f, "target {}", unsigned.target)?;
            writeln!(f, "value {} ETH", unsigned.value)?;
            writeln!(f, "data {}", unsigned.data)?;
        }
        if let Some(fee) = &self.fee {
            writeln!(f, "fee {fee} ETH")?;
        } else if let Some(max_fee) = &self.max_fee {
            writeln!(f, "max fee {max_fee} ETH")?;
        }
        if let Some(transaction) = &self.transaction {
            writeln!(f, "transaction {transaction}")?;
        }
        Ok(())
    }
}

impl Plan<'_> {
    fn report(&self, from: String, from_index: Option<u32>) -> TransferReport {
        TransferReport {
            dry_run: self.args.dry_run,
            from,
            from_index,
            to: self.to.address.to_string(),
            to_name: self.to.name.clone(),
            amount: self.format(self.amount),
            asset: self.asset.metadata().symbol.to_string(),
            token: self.asset.id().address().map(|token| token.to_string()),
            unsigned: None,
            fee: None,
            max_fee: None,
            transaction: None,
        }
    }

    /// `amount` of the plan's asset, in the asset's own units.
    fn format(&self, amount: U256) -> String {
        self.asset
            .format_amount(amount)
            .unwrap_or_else(|_| amount.to_string())
    }
}

pub async fn run(global: &GlobalArgs, args: &TransferArgs) -> Result<(), anyhow::Error> {
    let input = global.input();
    if !args.dry_run {
        args.consent.ensure_possible(input)?;
    }
    let instance = global.open().await?;
    let profile = args.profile.resolve(&instance, input).await?;
    let external = instance.external_signer(&profile).await?;
    let from = required(
        args.from.as_deref(),
        input,
        "--from",
        "From (index or address): ",
    )?;
    let asset = chosen_asset(&instance, &profile, args.asset.as_deref(), input).await?;
    let amount = required(
        args.amount.as_deref(),
        input,
        "--amount",
        &format!("Amount ({}): ", asset.metadata().symbol),
    )?;
    let amount = asset.parse_amount(&amount)?;
    if amount.is_zero() {
        return Err(failure::usage("amount must be greater than zero"));
    }
    let to = required(
        args.to.as_deref(),
        input,
        "--to",
        "To (address, ENS name, or stealth meta address): ",
    )?;
    let to_is_meta_address = to.starts_with(META_ADDRESS_PREFIX);
    let stealth = args.stealth || to_is_meta_address;
    let endpoint = instance.rpc().await?;
    let mut announce_call = None;
    let to = if stealth {
        ensure_phrase(
            &instance,
            &profile,
            "and sending to a stealth address is not implemented yet",
        )
        .await?;
        let (stealth_recipient, stealth_announce_call) =
            generate_stealth_address_and_announcement(&instance, endpoint.as_ref(), &to).await?;
        announce_call = Some(stealth_announce_call);
        stealth_recipient
    } else {
        let recipient: Recipient = to
            .parse()
            .map_err(|error: RecipientError| failure::usage(error.to_string()))?;
        recipient.resolve(endpoint.as_ref()).await?
    };
    let plan = Plan {
        global,
        args,
        instance: &instance,
        input,
        profile: &profile,
        endpoint,
        asset,
        amount,
        to,
        announce_call,
    };
    let source = source(&plan, external, &from).await?;
    from_account(&plan, source).await
}

/// A new stealth address for `to`, and the call that announces it.
///
/// `to` is a stealth meta address, or an address or ENS name with a registered one.
async fn generate_stealth_address_and_announcement(
    instance: &Instance,
    endpoint: &dyn NetworkEndpoint,
    to: &str,
) -> Result<(ResolvedRecipient, Call), anyhow::Error> {
    let deployment = deployment(instance.network()).ok_or_else(|| {
        failure::usage(format!(
            "{} has no known stealth registry",
            instance.network().id
        ))
    })?;
    let to_is_meta_address = to.starts_with(META_ADDRESS_PREFIX);
    let mut name = None;
    let meta_address = if to_is_meta_address {
        decode_meta_stealth_address_scheme_3(to)
            .map_err(|error| failure::usage(error.to_string()))?
    } else {
        let registrant: Recipient = to
            .parse()
            .map_err(|error: RecipientError| failure::usage(error.to_string()))?;
        let registrant = registrant.resolve(endpoint).await?;
        let registered_meta_address =
            get_registered_meta_address(endpoint, &deployment, registrant.address).await?;
        name = registrant.name;
        registered_meta_address
    };
    let announcement = new_announcement(&meta_address)?;
    let to = ResolvedRecipient {
        name,
        address: Address::from(announcement.stealth_address),
    };
    Ok((to, announce_call(&deployment, &announcement)))
}

async fn source(
    plan: &Plan<'_>,
    external: Option<ExternalSignerRecord>,
    from: &str,
) -> Result<DerivedAddress, anyhow::Error> {
    let profile_index = plan.profile.profile_index;
    let Some(external) = external else {
        let phrase = mnemonic(plan.instance, plan.profile).await?;
        return account_from(&phrase, profile_index, from);
    };
    let stored: Vec<DerivedAddress> = plan
        .instance
        .address_vault_records(plan.profile)
        .await?
        .into_iter()
        .map(|record| record.inner)
        .collect();
    if let Ok(index) = from.parse::<u32>() {
        if let Some(stored) = stored.iter().find(|stored| stored.index() == index) {
            return Ok(*stored);
        }
        let device = connect_seed_device(&external).await?;
        return Ok(device.standard_address(index, profile_index).await?);
    }
    let address = parse_address(from)?;
    if let Some(stored) = stored.iter().find(|stored| stored.address() == address) {
        return Ok(*stored);
    }
    handed_out_account(plan, &external, &stored, address).await
}

/// Finds `address` among the handed-out indices that have no address vault yet.
///
/// `receive` hands an index out, and only a rescan that finds it used stores its vault.
async fn handed_out_account(
    plan: &Plan<'_>,
    external: &ExternalSignerRecord,
    stored: &[DerivedAddress],
    address: Address,
) -> Result<DerivedAddress, anyhow::Error> {
    let profile_index = plan.profile.profile_index;
    let unstored: Vec<u32> = (0..plan.instance.next_fresh_index(plan.profile).await?)
        .filter(|index| !stored.iter().any(|stored| stored.index() == *index))
        .collect();
    if !unstored.is_empty() {
        let device = connect_seed_device(external).await?;
        eprintln!("Looking for this address on the hardware wallet...");
        for index in unstored {
            let account = device.standard_address(index, profile_index).await?;
            if account.address() == address {
                return Ok(account);
            }
        }
    }
    Err(failure::usage(format!(
        "{address} is not one of this profile's addresses; pass its index"
    )))
}

async fn chosen_asset(
    instance: &Instance,
    profile: &ProfileRecord,
    selector: Option<&str>,
    input: Input,
) -> Result<Asset, anyhow::Error> {
    let tracked = instance.profile_assets(profile).await?;
    let asset = match selector {
        Some(selector) => named_asset(selector, &tracked)?,
        None if input == Input::Terminal => pick_asset(&tracked, input)?,
        None => native_asset(&tracked)?,
    };
    Ok(asset.clone())
}

fn named_asset<'a>(selector: &str, tracked: &'a [Asset]) -> Result<&'a Asset, anyhow::Error> {
    find_asset(selector, tracked)?.ok_or_else(|| {
        failure::usage(format!(
            "{selector} is not an asset this profile tracks; see `edw asset list`, or track it with `edw asset add <address>`"
        ))
    })
}

fn native_asset(tracked: &[Asset]) -> Result<&Asset, anyhow::Error> {
    tracked
        .iter()
        .find(|asset| asset.id().address().is_none())
        .ok_or_else(|| failure::usage("this profile does not track the native asset; pass --asset"))
}

/// The `--asset` value that names `asset` again: its symbol, unless that names something else.
fn asset_selector(asset: &Asset, tracked: &[Asset]) -> String {
    let symbol = &asset.metadata().symbol;
    match (named_asset(symbol, tracked), asset.id().address()) {
        (Ok(named), _) if named.id() == asset.id() => symbol.to_string(),
        (_, Some(address)) => address.to_string(),
        (_, None) => symbol.to_string(),
    }
}

/// Asks which of `tracked` to send. The native asset sorts first, so it is the default.
fn pick_asset(tracked: &[Asset], input: Input) -> Result<&Asset, anyhow::Error> {
    if let [only] = tracked {
        input.imply("--asset", Some(asset_selector(only, tracked)));
        return Ok(only);
    }
    let choices: Vec<Choice> = tracked
        .iter()
        .map(|asset| {
            let symbol = &asset.metadata().symbol;
            let selector = asset_selector(asset, tracked);
            let label = if selector == *symbol {
                selector.clone()
            } else {
                format!("{symbol} ({selector})")
            };
            Choice::new(label, "--asset", selector)
        })
        .collect();
    match input.choose_or("Select an asset:", &choices, 0)? {
        Some(index) => Ok(&tracked[index]),
        None => native_asset(tracked),
    }
}

async fn from_account(plan: &Plan<'_>, account: DerivedAddress) -> Result<(), anyhow::Error> {
    let endpoint = plan.endpoint.as_ref();

    let (address, index) = (account.address(), account.index());
    let vault = AddressVault::new(address, plan.endpoint.clone());
    let asset_id = plan.asset.id();
    let call = vault.transfer(plan.to.address, &asset_id, plan.amount);
    if let Some(token) = asset_id.address() {
        let symbol = &plan.asset.metadata().symbol;
        let held = vault.balance(&asset_id).await?;
        if held < plan.amount {
            anyhow::bail!(
                "{} holds {} {symbol}, which does not cover {} {symbol}; add {} {symbol}",
                address,
                plan.format(held),
                plan.format(plan.amount),
                plan.format(plan.amount - held),
            );
        }
        Erc20::new(endpoint, token)
            .simulate_transfer(address, plan.to.address, plan.amount)
            .await?;
    }
    let balance = endpoint.balance(address).await?;
    if balance < call.value {
        anyhow::bail!(
            "{} holds {} ETH, which does not cover {} ETH; add {} ETH, plus gas",
            address,
            format_eth(balance),
            format_eth(call.value),
            format_eth(call.value - balance)
        );
    }
    let transfer_value = call.value;
    let calls: Vec<Call> = plan.announce_call.iter().cloned().chain([call]).collect();
    let executor = plan.instance.executor_for(plan.profile, &account).await?;
    let prepared = executor.prepare(&calls).await?;
    let max_fee = prepared.fee.max;
    let needed = transfer_value + max_fee;
    if balance < needed {
        anyhow::bail!(
            "{} holds {} ETH, but this transfer needs up to {} ETH: {} ETH sent plus up to {} ETH of gas; add {} ETH",
            address,
            format_eth(balance),
            format_eth(needed),
            format_eth(transfer_value),
            format_eth(max_fee),
            format_eth(needed - balance)
        );
    }

    let mut report = plan.report(address.to_string(), Some(index));
    if plan.args.dry_run {
        report.unsigned = Some(calls.iter().map(unsigned).collect());
        report.max_fee = Some(format_eth(max_fee));
        return report.emit(plan.global.mode());
    }
    let (recipient, announces) = match plan.announce_call {
        Some(_) => (
            "new stealth address ",
            "\nThe same transaction announces it.",
        ),
        None => ("", ""),
    };
    let summary = format!(
        "Transfer {} {} from {} ({}) to {recipient}{}.{announces}\nGas, up to {} ETH, is paid by that same account.\nIt installs the 7702 delegation if missing.",
        plan.format(plan.amount),
        plan.asset.metadata().symbol,
        index,
        address,
        plan.to,
        format_eth(max_fee)
    );
    if !confirm(plan.input, &plan.args.consent, &summary)? {
        declined();
        return Ok(());
    }
    let included = send(executor.as_ref(), prepared).await?;
    report.fee = Some(format_eth(included.fee));
    report.transaction = Some(included.transaction.to_string());
    report.emit(plan.global.mode())
}

fn unsigned(call: &Call) -> UnsignedLines {
    UnsignedLines {
        target: call.target.to_string(),
        value: format_eth(call.value),
        data: call.data.to_string(),
    }
}

fn required(
    given: Option<&str>,
    input: Input,
    flag: &'static str,
    label: &str,
) -> Result<String, anyhow::Error> {
    if let Some(value) = given {
        return Ok(value.to_string());
    }
    input
        .ask(flag, label)?
        .filter(|line| !line.is_empty())
        .ok_or_else(|| failure::usage(format!("pass {flag}")))
}

#[cfg(test)]
mod tests {
    use edw_primitives::{AssetId, AssetMetadata, NetworkId};

    use super::*;

    fn token(byte: u8, symbol: &str) -> Asset {
        Asset::new(
            AssetId::erc20(1, Address::repeat_byte(byte)),
            AssetMetadata::new(symbol.to_string(), symbol.to_string(), 18),
        )
    }

    #[test]
    fn a_picked_asset_is_named_again_by_its_recorded_selector() {
        let shaped = Address::repeat_byte(9).to_string();
        let mut tracked = Asset::default_assets(NetworkId::LOCAL);
        tracked.extend([
            token(1, "DAI"),
            token(2, "eth"),
            token(3, "FOO"),
            token(4, "FOO"),
            token(5, &shaped),
        ]);
        for asset in &tracked {
            let named = named_asset(&asset_selector(asset, &tracked), &tracked).unwrap();
            assert_eq!(named, asset);
        }
    }
}
