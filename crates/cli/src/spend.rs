use std::{collections::HashSet, sync::Arc};

use alloy_primitives::{Address, U256};
use alloy_signer_local::PrivateKeySigner;
use anyhow::Context;
use clap::{ArgGroup, Args};
use edw_core::{
    broadcast::submit_call,
    bundler::{BundlerList, Url},
    call::Call,
    external_signer::ExternalSignerRecord,
    instance::{FreshAddress, Instance},
    mnemonic::Mnemonic,
    network::NetworkEndpoint,
    profile::ProfileRecord,
    signer::{
        Signer,
        ledger::{LedgerAccount, LedgerDevice},
        note::NoteSigner,
        simple::SimpleSigner,
    },
    vault::tornadocash::{
        Asset, IncludedWithdrawal, PaymasterWithdrawal, PaymasterWithdrawalRequest,
        QuotedWithdrawal, SUPPORTED_ASSETS, TornadoNote, TornadoVault, WithdrawalCost,
        denominations, format_amount, format_eth, parse_amount, parse_wei,
        quote_paymaster_withdrawal, resolve_asset, token_address,
    },
};
use zeroize::Zeroizing;

use crate::{
    failure,
    input::{Choice, Input},
};

pub struct Account {
    pub index: u32,
    pub address: Address,
    pub signer: Arc<dyn Signer>,
}

/// A profile's keys for one command: its recovery phrase, or one connection to its device.
pub enum Keys {
    Phrase(Mnemonic),
    Device(LedgerDevice),
}

pub struct ShieldedWithdrawal<'a> {
    pub owner: Arc<dyn Signer>,
    pub endpoint: &'a dyn NetworkEndpoint,
    pub vault: &'a TornadoVault<NoteSigner>,
    pub notes: &'a [TornadoNote],
    pub forward_to: Option<Address>,
    pub tail_calls: &'a [Call],
    pub asset: &'a Asset,
    pub minimum_forward: Option<U256>,
    pub bundler_urls: &'a [Url],
}

#[derive(Args, Debug)]
pub struct Consent {
    /// Broadcast without asking. Without a terminal, nothing is broadcast unless this is set.
    #[arg(long)]
    yes: bool,
}

#[derive(Args, Debug)]
#[command(group = ArgGroup::new("amount_flags").args(["amount", "amount_raw"]))]
pub struct AmountArgs {
    /// Decimal amount of the asset, for example `1.1`. Must be a sum of this chain's Tornado
    /// denominations.
    #[arg(long)]
    amount: Option<String>,
    /// The amount in the asset's base units (wei for ETH), instead of `--amount`.
    #[arg(long, hide_short_help = true)]
    amount_raw: Option<String>,
}

impl Consent {
    pub fn ensure_possible(&self, input: Input) -> Result<(), anyhow::Error> {
        if self.yes || input == Input::Terminal {
            Ok(())
        } else {
            Err(failure::usage(
                "nothing was broadcast; without a terminal to confirm at, pass --yes",
            ))
        }
    }
}

impl AmountArgs {
    pub const fn given(&self) -> bool {
        self.amount.is_some() || self.amount_raw.is_some()
    }

    /// The amount in `asset`'s base units, prompted for at a terminal.
    pub async fn resolve(
        &self,
        input: Input,
        asset: &Asset,
        chain_id: u64,
        instance: &Instance,
        profile: &ProfileRecord,
    ) -> Result<U256, anyhow::Error> {
        match (&self.amount, &self.amount_raw) {
            (Some(value), _) => Ok(parse_amount(value, asset.decimals())?),
            (None, Some(value)) => Ok(parse_wei(value)?),
            (None, None) => {
                let selection = instance.profile_pool_selection(profile).await?;
                let sizes: Vec<String> = denominations(chain_id, asset, selection)
                    .into_iter()
                    .map(|size| format_amount(size, asset.decimals()))
                    .collect();
                let label = format!(
                    "Amount ({}; a sum of {}): ",
                    asset.symbol().to_uppercase(),
                    sizes.join(", ")
                );
                let value = input
                    .ask("--amount", &label)?
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| failure::usage("pass --amount"))?;
                Ok(parse_amount(&value, asset.decimals())?)
            }
        }
    }
}

impl Keys {
    pub async fn open(instance: &Instance, profile: &ProfileRecord) -> Result<Self, anyhow::Error> {
        match instance.external_signer(profile).await? {
            Some(external) => {
                eprintln!("Connecting to the hardware wallet...");
                Ok(Self::Device(external.connect_device().await?))
            }
            None => Ok(Self::Phrase(mnemonic(instance, profile).await?)),
        }
    }

    pub async fn account(&self, profile_index: u32, index: u32) -> Result<Account, anyhow::Error> {
        match self {
            Self::Phrase(phrase) => account_at(phrase, profile_index, index),
            Self::Device(device) => {
                let account = device.account(index, profile_index).await?;
                Ok(Account {
                    index,
                    address: account.address(),
                    signer: Arc::new(account),
                })
            }
        }
    }

    pub async fn fresh_address(
        &self,
        instance: &Instance,
        profile: &ProfileRecord,
        endpoint: &dyn NetworkEndpoint,
    ) -> Result<FreshAddress, anyhow::Error> {
        match self {
            Self::Phrase(phrase) => Ok(instance.fresh_address(profile, phrase, endpoint).await?),
            Self::Device(device) => {
                let reader = &device.account(0, profile.profile_index).await?;
                instance
                    .fresh_address_with(profile, endpoint, |index| async move {
                        Ok::<_, anyhow::Error>(
                            reader
                                .standard_address(index, profile.profile_index)
                                .await?,
                        )
                    })
                    .await
            }
        }
    }

    /// Tells the user which `requests` the device is about to get, for a hardware wallet.
    pub fn confirm_on_device(&self, requests: &str) {
        if let Self::Device(_) = self {
            eprintln!("Approve on the hardware wallet: {requests}. Each is numbered below.");
        }
    }

    async fn note_signer(&self, profile_index: u32) -> Result<NoteSigner, anyhow::Error> {
        Ok(match self {
            Self::Phrase(phrase) => NoteSigner::Phrase(PrivateKeySigner::from_signing_key(
                phrase.keychain_key(profile_index)?,
            )),
            Self::Device(device) => NoteSigner::Ledger(device.note_signer(profile_index).await?),
        })
    }
}

pub async fn mnemonic(
    instance: &Instance,
    profile: &ProfileRecord,
) -> Result<Mnemonic, anyhow::Error> {
    let phrase: Zeroizing<String> = instance.recovery_phrase(profile).await?;
    Ok(Mnemonic::parse(phrase.as_str())?)
}

/// Refuses `profile` when it is on a hardware wallet.
///
/// `reason` completes "<profile> is on a hardware wallet, ".
pub async fn ensure_phrase(
    instance: &Instance,
    profile: &ProfileRecord,
    reason: &str,
) -> Result<(), anyhow::Error> {
    if instance.external_signer(profile).await?.is_some() {
        return Err(failure::usage(format!(
            "{} is on a hardware wallet, {reason}",
            profile.display_name()
        )));
    }
    Ok(())
}

pub async fn connect_signer(
    external: &ExternalSignerRecord,
    address_index: u32,
    profile_index: u32,
) -> Result<LedgerAccount, anyhow::Error> {
    eprintln!("Connecting to the hardware wallet...");
    Ok(external.connect(address_index, profile_index).await?)
}

pub fn account_at(
    mnemonic: &Mnemonic,
    profile_index: u32,
    index: u32,
) -> Result<Account, anyhow::Error> {
    let signer = SimpleSigner::from_key(mnemonic.standard_address_key(index, profile_index)?);
    Ok(Account {
        index,
        address: signer.address(),
        signer: Arc::new(signer),
    })
}

pub fn account_by_address(
    mnemonic: &Mnemonic,
    profile_index: u32,
    address: &str,
) -> Result<Account, anyhow::Error> {
    let address = parse_address(address)?;
    for index in 0..1000 {
        let account = account_at(mnemonic, profile_index, index)?;
        if account.address == address {
            return Ok(account);
        }
    }
    anyhow::bail!(
        "address {address} is not one of the first 1000 standard addresses of this profile"
    )
}

pub fn parse_address(text: &str) -> Result<Address, anyhow::Error> {
    edw_core::recipient::parse_address(text).map_err(|error| failure::usage(error.to_string()))
}

pub fn recipient_address(text: &str) -> Result<Address, anyhow::Error> {
    edw_core::recipient::recipient_address(text).map_err(|error| failure::usage(error.to_string()))
}

pub async fn open_vault(
    instance: &Instance,
    profile: &ProfileRecord,
    keys: &Keys,
    endpoint: Arc<dyn NetworkEndpoint>,
) -> Result<TornadoVault<NoteSigner>, anyhow::Error> {
    let signer = keys.note_signer(profile.profile_index).await?;
    Ok(instance
        .open_tornado_vault(profile, signer, endpoint)
        .await?)
}

pub fn confirm(input: Input, consent: &Consent, summary: &str) -> Result<bool, anyhow::Error> {
    consent.ensure_possible(input)?;
    if consent.yes {
        return Ok(true);
    }
    eprintln!("{summary}");
    input.confirm("Broadcast this transaction? [y/N] ")
}

pub fn declined() {
    eprintln!("Not broadcast.");
}

pub async fn send_one(
    endpoint: &dyn NetworkEndpoint,
    signer: Arc<dyn Signer>,
    call: &Call,
) -> Result<String, anyhow::Error> {
    Ok(submit_call(endpoint, signer, call).await?.to_string())
}

pub fn note_eth(note: &TornadoNote) -> String {
    format_eth(U256::from(note.pool.amount_wei))
}

pub fn ensure_paymaster(notes: &[TornadoNote]) -> Result<(), anyhow::Error> {
    let sponsor = notes.first().context("no notes to withdraw")?;
    if sponsor.pool.paymaster.is_none() {
        anyhow::bail!(
            "the {} {} pool has no paymaster, so this withdrawal cannot be bundled",
            sponsor.pool.amount(),
            sponsor.pool.symbol().to_uppercase()
        );
    }
    Ok(())
}

pub fn first_bundler(urls: &[Url]) -> Result<String, anyhow::Error> {
    urls.first()
        .map(ToString::to_string)
        .context("no bundler configured; add one with `edw network bundler add --url <url>`")
}

/// Proves `notes` into one paymaster user operation and submits it. The caller stores the fresh
/// address after this returns, then waits for the receipt.
pub async fn submit_shielded(
    withdrawal: ShieldedWithdrawal<'_>,
) -> Result<PaymasterWithdrawal, anyhow::Error> {
    Ok(quote_shielded(withdrawal).await?.submit().await?)
}

pub async fn quote_shielded(
    withdrawal: ShieldedWithdrawal<'_>,
) -> Result<QuotedWithdrawal<'_, NoteSigner>, anyhow::Error> {
    let chain_id = withdrawal.endpoint.network_id().await?;
    let provider = withdrawal
        .endpoint
        .provider()
        .context("this endpoint cannot submit a user operation")?;
    let bundlers = BundlerList::from_urls(withdrawal.bundler_urls)?;
    Ok(quote_paymaster_withdrawal(PaymasterWithdrawalRequest {
        vault: withdrawal.vault,
        provider,
        owner: withdrawal.owner,
        asset: withdrawal.asset,
        tail_calls: withdrawal.tail_calls,
        notes: withdrawal.notes,
        forward_to: withdrawal.forward_to,
        minimum_forward: withdrawal.minimum_forward,
        chain_id,
        bundlers,
    })
    .await?)
}

pub async fn measured(included: &IncludedWithdrawal) -> Option<WithdrawalCost> {
    match included.measure().await {
        Ok(cost) => Some(cost),
        Err(error) => {
            eprintln!("Warning: {error}");
            None
        }
    }
}

pub async fn keep_fresh(instance: &Instance, profile: &ProfileRecord, fresh: &FreshAddress) {
    let stored = async {
        instance.commit_fresh_address(profile, fresh.index).await?;
        instance
            .add_address_vault(profile, fresh.index, fresh.address)
            .await
    };
    if let Err(error) = stored.await {
        eprintln!(
            "Warning: fresh address {} was not stored ({error}); `edw profile rescan` lists it once the operation lands.",
            fresh.address
        );
    }
}

/// The Tornado asset named by symbol or token address. Unnamed, it is the chain's only one, else
/// picked at a terminal, else ETH.
///
/// # Errors
///
/// Fails when the named asset, or ETH by default, has no Tornado pools on `chain_id`.
pub fn tornado_asset(
    selector: Option<&str>,
    chain_id: u64,
    input: Input,
) -> Result<Asset, anyhow::Error> {
    let Some(selector) = selector else {
        let assets = tornado_assets(chain_id);
        let symbols: Vec<String> = assets
            .iter()
            .map(|asset| asset.symbol().to_uppercase())
            .collect();
        if let [only] = symbols.as_slice() {
            input.imply("--asset", Some(only.clone()));
            return Ok(assets[0].clone());
        }
        let choices: Vec<Choice> = symbols
            .iter()
            .map(|symbol| Choice::new(symbol.clone(), "--asset", symbol.clone()))
            .collect();
        if !choices.is_empty()
            && let Some(choice) = input.choose_or("Select an asset:", &choices, 0)?
        {
            return Ok(assets[choice].clone());
        }
        return resolve_asset("ETH", chain_id).map_err(failure::usage);
    };
    if shaped_like_address(selector) {
        let address = parse_address(selector)?;
        return tornado_assets(chain_id)
            .into_iter()
            .find(|asset| token_address(asset) == Some(address))
            .ok_or_else(|| {
                failure::usage(format!(
                    "{address} is not a token with Tornado pools on this chain"
                ))
            });
    }
    resolve_asset(selector, chain_id).map_err(failure::usage)
}

/// The assets `--asset` accepts on `chain_id`, ETH first.
fn tornado_assets(chain_id: u64) -> Vec<Asset> {
    SUPPORTED_ASSETS
        .iter()
        .filter_map(|symbol| resolve_asset(symbol, chain_id).ok())
        .collect()
}

pub fn shaped_like_address(selector: &str) -> bool {
    selector.len() == 42
        && selector
            .get(..2)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("0x"))
}

/// Same TARGET:CALLDATA[:VALUE] grammar as kohaku-cli. Values are always wei.
pub fn parse_tail_calls(raw: &str) -> Result<Vec<Call>, String> {
    raw.split(',').enumerate().map(|(index, entry)| {
        let parts: Vec<_> = entry.split(':').map(str::trim).collect();
        let invalid = || format!("invalid tail call {index}; expected TARGET:0xCALLDATA[:VALUE], with decimal or 0x wei value");
        if !(2..=3).contains(&parts.len()) || parts.iter().any(|p| p.is_empty()) { return Err(invalid()); }
        if !parts[0].starts_with("0x") || parts[0].len() != 42 { return Err(invalid()); }
        let target = parts[0].parse().map_err(|_| invalid())?;
        if !parts[1].starts_with("0x") || parts[1].len() % 2 != 0 { return Err(invalid()); }
        let data = parts[1].parse().map_err(|_| invalid())?;
        let value = match parts.get(2) {
            None => U256::ZERO,
            Some(value) if value.starts_with("0x") && value.len() > 2 && value[2..].bytes().all(|b| b.is_ascii_hexdigit()) => U256::from_str_radix(&value[2..], 16).map_err(|_| invalid())?,
            Some(value) => parse_wei(value).map_err(|_| invalid())?,
        };
        Ok(Call::new(target, data, value))
    }).collect()
}

/// The note requests spending `notes` makes: one per nonce, as notes on a nonce share a signature.
pub fn spend_requests(notes: &[TornadoNote]) -> String {
    let nonces: HashSet<u64> = notes.iter().map(|note| note.nonce).collect();
    note_requests(nonces.len())
}

/// `count` note requests, as the device prompts for them.
pub fn note_requests(count: usize) -> String {
    match count {
        1 => "1 note request".to_string(),
        count => format!("{count} note requests"),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn tails_preserve_order_calldata_and_decimal_or_hex_wei() {
        let target = "0x1111111111111111111111111111111111111111";
        let calls = parse_tail_calls(&format!(
            " {target}:0x ,{target}:0x1234:42,{target}:0xab:0x2a"
        ))
        .expect("valid tails");
        assert_eq!(calls.len(), 3);
        assert!(calls[0].data.is_empty());
        assert_eq!(calls[0].value, U256::ZERO);
        assert_eq!(calls[1].data.as_ref(), &[0x12, 0x34]);
        assert_eq!(calls[1].value, U256::from(42));
        assert_eq!(calls[2].value, U256::from(42));
    }

    #[test]
    fn tails_reject_malformed_entries_and_overflow() {
        let target = "0x1111111111111111111111111111111111111111";
        for entry in [
            String::new(),
            format!("{target}:0x,"),
            "nope:0x".into(),
            format!("{target}:0x1"),
            format!("{target}:aa"),
            format!("{target}:0xgg"),
            format!("{target}:0x:-1"),
            format!("{target}:0x:1.5"),
            format!("{target}:0x:0x"),
            format!("{target}:0x:0x+1"),
            format!("{}:0x", &target[2..]),
            format!("{target}:0x:1:2"),
            format!("{target}:0x:0x1{}", "0".repeat(64)),
        ] {
            assert!(parse_tail_calls(&entry).is_err(), "accepted {entry}");
        }
    }

    #[test]
    fn an_unnamed_asset_without_a_terminal_is_eth_where_eth_has_pools() {
        assert_eq!(
            tornado_asset(None, 1, Input::Disabled).ok(),
            Some(Asset::ETH)
        );
        assert!(tornado_asset(None, 137, Input::Disabled).is_err());
    }

    #[test]
    fn a_token_address_names_only_a_tornado_asset_on_that_chain() {
        let usdc = token_address(&Asset::ETHEREUM_USDC)
            .expect("an ERC-20")
            .to_string();
        assert_eq!(
            tornado_asset(Some(&usdc), 1, Input::Disabled).ok(),
            Some(Asset::ETHEREUM_USDC)
        );
        assert!(tornado_asset(Some(&usdc), 11_155_111, Input::Disabled).is_err());
    }

    #[test]
    fn command_parser_checks_amount_and_tail_conflicts() {
        use clap::Parser;
        for command in ["shield", "unshield"] {
            assert!(
                crate::Cli::try_parse_from(["edw", command, "--amount", "100", "--asset", "USDC"])
                    .is_ok()
            );
            assert!(
                crate::Cli::try_parse_from([
                    "edw",
                    command,
                    "--amount-raw",
                    "100",
                    "--amount",
                    "100"
                ])
                .is_err()
            );
        }
        assert!(crate::Cli::try_parse_from(["edw", "unshield", "--tail-calls", "nope"]).is_err());
        assert!(
            crate::Cli::try_parse_from([
                "edw",
                "unshield",
                "--tail-calls",
                "0x1111111111111111111111111111111111111111:0x",
                "--to",
                "0x1111111111111111111111111111111111111111"
            ])
            .is_err()
        );
    }
}
