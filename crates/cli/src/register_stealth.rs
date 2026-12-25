use std::fmt;

use clap::Args;
use edw_core::{
    asset::format_eth,
    stealth::{deployment, register_keys_call},
};
use serde::Serialize;

use crate::{
    GlobalArgs, failure,
    profile::ProfileArg,
    report::Report,
    spend::{
        Consent, account_at, account_by_address, confirm, declined, ensure_phrase, mnemonic, send,
    },
};

#[derive(Args, Debug)]
pub struct RegisterStealthArgs {
    /// An index, or a `0x` address of one, to register the meta address against.
    #[arg(long)]
    from: Option<String>,
    #[command(flatten)]
    profile: ProfileArg,
    /// Print the transaction's fee estimate, then stop without signing.
    #[arg(long)]
    dry_run: bool,
    #[command(flatten)]
    consent: Consent,
}

#[derive(Serialize)]
struct RegisterStealthReport {
    dry_run: bool,
    from: String,
    from_index: u32,
    registry: String,
    max_fee: String,
    fee: Option<String>,
    transaction: Option<String>,
}

impl Report for RegisterStealthReport {
    const KIND: &'static str = "edw/register-stealth";
    const VERSION: u32 = 1;
}

impl fmt::Display for RegisterStealthReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.dry_run {
            writeln!(f, "dry run: nothing was signed or sent")?;
        }
        writeln!(f, "from {} {}", self.from_index, self.from)?;
        writeln!(f, "registry {}", self.registry)?;
        match &self.fee {
            Some(fee) => writeln!(f, "fee {fee} ETH")?,
            None => writeln!(f, "max fee {} ETH", self.max_fee)?,
        }
        if let Some(transaction) = &self.transaction {
            writeln!(f, "transaction {transaction}")?;
        }
        Ok(())
    }
}

pub async fn run(global: &GlobalArgs, args: &RegisterStealthArgs) -> Result<(), anyhow::Error> {
    let input = global.input();
    if !args.dry_run {
        args.consent.ensure_possible(input)?;
    }
    let instance = global.open().await?;
    let profile = args.profile.resolve(&instance, input).await?;
    ensure_phrase(
        &instance,
        &profile,
        "and stealth keys come from a recovery phrase",
    )
    .await?;
    let deployment = deployment(instance.network()).ok_or_else(|| {
        failure::usage(format!(
            "{} has no known stealth registry",
            instance.network().id
        ))
    })?;
    let from = match &args.from {
        Some(from) => from.clone(),
        None => input
            .ask("--from", "From (index or address): ")?
            .filter(|line| !line.is_empty())
            .ok_or_else(|| failure::usage("pass --from"))?,
    };
    let phrase = mnemonic(&instance, &profile).await?;
    let account = if let Ok(index) = from.parse::<u32>() {
        account_at(&phrase, profile.profile_index, index)?
    } else {
        account_by_address(&phrase, profile.profile_index, &from)?
    };
    let meta_address = phrase.stealth_meta_address_scheme_3(profile.profile_index)?;
    let register_keys_call = register_keys_call(&deployment, &meta_address);
    let endpoint = instance.rpc().await?;
    let executor = instance.executor_for(&profile, &account, &endpoint).await?;
    let prepared = executor.prepare(&[register_keys_call]).await?;

    let mut report = RegisterStealthReport {
        dry_run: args.dry_run,
        from: account.address.to_string(),
        from_index: account.index,
        registry: deployment.registry.to_string(),
        max_fee: format_eth(prepared.fee.max),
        fee: None,
        transaction: None,
    };
    if args.dry_run {
        return report.emit(global.mode());
    }
    let summary = format!(
        "Register this profile's stealth meta address against {} ({}).\nThe registration is public.\nIt installs the 7702 delegation if missing.",
        account.index, account.address
    );
    if !confirm(input, &args.consent, &summary)? {
        declined();
        return Ok(());
    }
    let included = send(executor.as_ref(), prepared).await?;
    report.fee = Some(format_eth(included.fee));
    report.transaction = Some(included.transaction.to_string());
    report.emit(global.mode())
}
