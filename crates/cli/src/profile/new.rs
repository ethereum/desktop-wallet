use std::{
    fmt,
    io::{self, IsTerminal},
};

use clap::{ArgGroup, Args};
use edw_core::profile::ProfileRecord;
use serde::Serialize;

use crate::{
    failure,
    global_args::GlobalArgs,
    input::{Choice, Input},
    profile::{
        ProfileSummary, first_address_vault, phrase_profiles, prompt_profile_name, selector_of,
        try_scan,
    },
    report::Report,
    spend::ensure_phrase,
};

#[derive(Args, Debug)]
#[command(group = ArgGroup::new("phrase").args(["new_phrase", "phrase_of"]))]
pub struct NewArgs {
    /// A name to select the profile by. Prompted for at a terminal.
    #[arg(long)]
    name: Option<String>,
    /// Create the profile on a new recovery phrase.
    #[arg(long)]
    new_phrase: bool,
    /// Create the profile on the recovery phrase this profile uses.
    #[arg(long, value_name = "PROFILE")]
    phrase_of: Option<String>,
    /// Generate a 24-word phrase instead of 12.
    #[arg(long, conflicts_with = "phrase_of")]
    long_phrase: bool,
    /// Profile index to create. Defaults to 0 on a new phrase, else the smallest unused.
    #[arg(long, hide_short_help = true)]
    index: Option<u32>,
}

#[derive(Serialize)]
struct NewReport {
    profile: ProfileSummary,
    new_phrase: bool,
}

impl NewArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let input = global.input();
        let shared = if self.new_phrase {
            None
        } else if let Some(selector) = &self.phrase_of {
            let profile = instance.profile(selector).await?;
            ensure_phrase(
                &instance,
                &profile,
                "which keeps its recovery phrase on the device",
            )
            .await?;
            Some(profile.mnemonic_index)
        } else {
            choose_phrase(&phrase_profiles(&instance).await?, input)?
        };
        if self.long_phrase && shared.is_some() {
            return Err(failure::usage(
                "--long-phrase only applies to a new recovery phrase",
            ));
        }
        let name = prompt_profile_name(self.name.clone(), input)?;

        let profile = if let Some(mnemonic_index) = shared {
            instance
                .add_profile(mnemonic_index, self.index, name)
                .await?
        } else {
            let (mnemonic, profile) = instance
                .generate_profile(self.long_phrase, self.index.unwrap_or(0), name)
                .await?;
            if global.non_interactive || !io::stdout().is_terminal() {
                eprintln!(
                    "The recovery phrase was not shown. Run `edw profile reveal-phrase` at a terminal to back it up."
                );
            } else {
                println!("Write this recovery phrase down now.");
                println!();
                println!("{}", mnemonic.phrase);
                println!();
            }
            profile
        };
        // A new phrase has never been used, but another wallet may have used a stored one.
        let scan = if shared.is_some() {
            try_scan(&instance, &profile).await
        } else {
            None
        };
        let vaults = match scan {
            Some(proposed) if !proposed.is_empty() => proposed,
            _ => first_address_vault(&instance, &profile).await?,
        };
        instance.add_address_vaults(&profile, vaults).await?;
        NewReport {
            profile: ProfileSummary::new(&profile),
            new_phrase: shared.is_none(),
        }
        .emit(global.mode())
    }
}

impl Report for NewReport {
    const KIND: &'static str = "edw/profile-new";
    const VERSION: u32 = 4;
}

impl fmt::Display for NewReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Created profile {}.", self.profile)
    }
}

/// `None` for a new recovery phrase, else the stored phrase to create the profile on.
///
/// With no stored phrase there is nothing to pick, so it is a new one.
fn choose_phrase(profiles: &[ProfileRecord], input: Input) -> Result<Option<u32>, anyhow::Error> {
    let mut phrases: Vec<(&ProfileRecord, Vec<String>)> = Vec::new();
    let mut sorted: Vec<&ProfileRecord> = profiles.iter().collect();
    sorted.sort_by_key(|profile| profile.key());
    for profile in sorted {
        match phrases.last_mut() {
            Some((first, names)) if first.mnemonic_index == profile.mnemonic_index => {
                names.push(profile.display_name());
            }
            _ => phrases.push((profile, vec![profile.display_name()])),
        }
    }
    if phrases.is_empty() {
        input.imply("--new-phrase", None);
        return Ok(None);
    }

    let choices: Vec<Choice> =
        std::iter::once(Choice::flag("a new recovery phrase", "--new-phrase"))
            .chain(phrases.iter().map(|(first, names)| {
                Choice::new(
                    format!("the recovery phrase of {}", names.join(", ")),
                    "--phrase-of",
                    selector_of(first, profiles),
                )
            }))
            .collect();
    let choice = input
        .choose("Create the profile on:", &choices)?
        .ok_or_else(|| failure::usage("pass --new-phrase or --phrase-of <profile>"))?;
    Ok(choice
        .checked_sub(1)
        .map(|index| phrases[index].0.mnemonic_index))
}
