use std::sync::Arc;

use alloy_primitives::Address;
use anyhow::Context;
use clap::Args;
use edw_core::{
    bundler::Url,
    external_signer::{ExternalSignerDevice, ExternalSignerRecord, SeedDevice},
    instance::Instance,
    mnemonic::Mnemonic,
    profile::ProfileRecord,
};
use edw_signer::EcdsaSigner;
use edw_signer_private_key::PrivateKeySigner;
use zeroize::Zeroizing;

use crate::{failure, input::Input};

pub struct Account {
    pub index: u32,
    pub address: Address,
    pub signer: Arc<dyn EcdsaSigner>,
}

#[derive(Args, Debug)]
pub struct Consent {
    /// Broadcast without asking. Without a terminal, nothing is broadcast unless this is set.
    #[arg(long)]
    yes: bool,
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

pub async fn connect_seed_device(
    external: &ExternalSignerRecord,
) -> Result<Box<dyn SeedDevice>, anyhow::Error> {
    eprintln!("Connecting to the hardware wallet...");
    let ExternalSignerDevice::Seed(device) = external.connect().await?;
    Ok(device)
}

pub fn account_at(
    mnemonic: &Mnemonic,
    profile_index: u32,
    index: u32,
) -> Result<Account, anyhow::Error> {
    let key = mnemonic.standard_address_key(index, profile_index)?;
    let signer = PrivateKeySigner::from_signing_key(key);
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

pub fn first_bundler(urls: &[Url]) -> Result<String, anyhow::Error> {
    urls.first()
        .map(ToString::to_string)
        .context("no bundler configured; add one with `edw network bundler add --url <url>`")
}

pub fn shaped_like_address(selector: &str) -> bool {
    selector.len() == 42
        && selector
            .get(..2)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("0x"))
}
