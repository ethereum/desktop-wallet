use std::fmt;

use clap::Args;
use edw_core::{
    external_signer::{ExternalSigner, ExternalSignerRecord},
    recipient::encode_meta_stealth_address_scheme_3,
};
use serde::Serialize;

use crate::{
    GlobalArgs,
    profile::ProfileArg,
    report::Report,
    spend::{connect_seed_device, ensure_phrase, mnemonic},
};

#[derive(Args, Debug)]
pub struct ReceiveArgs {
    /// Print the next address without storing it.
    #[arg(long)]
    peek: bool,
    /// Print the profile's scheme 3 stealth meta address.
    #[arg(long)]
    stealth: bool,
    #[command(flatten)]
    profile: ProfileArg,
}

#[derive(Serialize)]
struct FreshReport {
    index: u32,
    path: String,
    address: String,
    stored: bool,
}

#[derive(Serialize)]
struct StealthReceiveReport {
    meta_address: String,
}

/// A Safe has one address, so a wedgie profile receives there every time.
#[derive(Serialize)]
struct SafeReceiveReport {
    safe: String,
}

impl Report for SafeReceiveReport {
    const KIND: &'static str = "edw/receive-safe";
    const VERSION: u32 = 1;
}

impl fmt::Display for SafeReceiveReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.safe)
    }
}

impl Report for FreshReport {
    const KIND: &'static str = "edw/receive";
    const VERSION: u32 = 1;
}

impl fmt::Display for FreshReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let stored = if self.stored { "stored" } else { "not stored" };
        write!(
            f,
            "{}\n{}\n{}\n{stored}",
            self.index, self.path, self.address
        )
    }
}

impl Report for StealthReceiveReport {
    const KIND: &'static str = "edw/receive-stealth";
    const VERSION: u32 = 1;
}

impl fmt::Display for StealthReceiveReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.meta_address)
    }
}

pub async fn run(global: &GlobalArgs, args: &ReceiveArgs) -> Result<(), anyhow::Error> {
    let instance = global.open().await?;
    let input = global.input();
    let profile = args.profile.resolve(&instance, input).await?;
    if args.stealth {
        ensure_phrase(
            &instance,
            &profile,
            "and stealth keys come from a recovery phrase",
        )
        .await?;
        let phrase = mnemonic(&instance, &profile).await?;
        let meta_address = phrase.stealth_meta_address_scheme_3(profile.profile_index)?;
        return StealthReceiveReport {
            meta_address: encode_meta_stealth_address_scheme_3(&meta_address),
        }
        .emit(global.mode());
    }
    let external = instance.external_signer(&profile).await?;
    if let Some(ExternalSignerRecord {
        signer: ExternalSigner::Wedgie { safe, .. },
        ..
    }) = external
    {
        return SafeReceiveReport {
            safe: safe.to_string(),
        }
        .emit(global.mode());
    }
    let endpoint = instance.rpc().await?;
    let fresh = if let Some(external) = external {
        let device = &connect_seed_device(&external).await?;
        eprintln!("Looking for a fresh address...");
        instance
            .fresh_address_with(&profile, endpoint.as_ref(), |index| async move {
                Ok::<_, anyhow::Error>(
                    device
                        .standard_address(index, profile.profile_index)
                        .await?,
                )
            })
            .await?
    } else {
        let phrase = mnemonic(&instance, &profile).await?;
        eprintln!("Looking for a fresh address...");
        instance
            .fresh_address(&profile, &phrase, endpoint.as_ref())
            .await?
    };
    let stored = if args.peek {
        false
    } else {
        instance.commit_fresh_address(&profile, fresh.index).await?;
        instance
            .add_address_vault(&profile, fresh.index, fresh.address)
            .await?;
        true
    };
    FreshReport {
        index: fresh.index,
        path: path(profile.profile_index, fresh.index),
        address: fresh.address.to_string(),
        stored,
    }
    .emit(global.mode())
}

fn path(profile_index: u32, index: u32) -> String {
    format!("m/44'/60'/{profile_index}'/0/{index}")
}
