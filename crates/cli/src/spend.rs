use std::time::Duration;

use alloy_primitives::{Address, TxHash, U256};
use anyhow::Context;
use clap::Args;
use edw_core::{
    derived_address::DerivedAddress,
    external_signer::{ExternalSignerDevice, ExternalSignerRecord, SeedDevice},
    instance::Instance,
    mnemonic::{Mnemonic, scan::MAX_INDEX},
    profile::ProfileRecord,
};
use edw_executor::{Executor, ExecutorError, Prepared};
use zeroize::Zeroizing;

use crate::{failure, input::Input};

const INCLUSION_TIMEOUT: Duration = Duration::from_mins(2);

pub struct Included {
    pub transaction: TxHash,
    pub fee: U256,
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

/// The standard address `from` names as an index or an address.
pub fn account_from(
    mnemonic: &Mnemonic,
    profile_index: u32,
    from: &str,
) -> Result<DerivedAddress, anyhow::Error> {
    if let Ok(index) = from.parse::<u32>() {
        return Ok(mnemonic.standard_address(index, profile_index)?);
    }
    account_by_address(mnemonic, profile_index, from)
}

fn account_by_address(
    mnemonic: &Mnemonic,
    profile_index: u32,
    address: &str,
) -> Result<DerivedAddress, anyhow::Error> {
    let address = parse_address(address)?;
    for index in 0..MAX_INDEX {
        let account = mnemonic.standard_address(index, profile_index)?;
        if account.address() == address {
            return Ok(account);
        }
    }
    anyhow::bail!(
        "address {address} is not one of the first {MAX_INDEX} standard addresses of this profile"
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

/// Signs and sends `prepared`, then waits until it is included.
pub async fn send(executor: &dyn Executor, prepared: Prepared) -> Result<Included, anyhow::Error> {
    let id = match executor.execute(prepared).await {
        Ok(id) => id,
        Err(ExecutorError::Rejected) => {
            anyhow::bail!("rejected on the hardware wallet; nothing was broadcast")
        }
        Err(error) => return Err(error.into()),
    };

    let receipt = executor
        .await_call(id, INCLUSION_TIMEOUT)
        .await
        .with_context(|| format!("transaction {} was sent and may still be mined", id.0))?;

    if !receipt.status {
        anyhow::bail!("transaction {} reverted", receipt.transaction_hash);
    }

    Ok(Included {
        transaction: receipt.transaction_hash,
        fee: U256::from(receipt.gas_used) * U256::from(receipt.gas_price),
    })
}

pub fn shaped_like_address(selector: &str) -> bool {
    selector.len() == 42
        && selector
            .get(..2)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("0x"))
}
