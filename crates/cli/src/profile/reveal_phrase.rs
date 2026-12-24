use std::io::{self, IsTerminal};

use clap::Args;
use edw_core::{instance::Instance, profile::ProfileRecord};

use crate::{
    failure,
    global_args::GlobalArgs,
    profile::{ON_DEVICE, ProfileArg},
    spend::ensure_phrase,
    unlock,
};

#[derive(Args, Debug)]
pub struct RevealPhraseArgs {
    #[command(flatten)]
    profile: ProfileArg,
}

impl RevealPhraseArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        if global.non_interactive {
            return Err(failure::usage(
                "profile reveal-phrase never prints the phrase with --non-interactive",
            ));
        }
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Err(failure::usage(
                "profile reveal-phrase only runs at a terminal",
            ));
        }

        let input = global.input();

        let network_id = unlock::session_network(input, &global.data_dir())?;

        //? Unconditionally prompt for the decryption password instead of allowing env vars or session-based unlocks.
        let password = unlock::prompt_password(input, "Decryption password: ")?;
        let instance = Instance::open(&global.data_dir(), network_id, password.as_bytes()).await?;

        let profile = self
            .profile
            .resolve_phrase_profile(&instance, input)
            .await?;
        ensure_phrase(&instance, &profile, ON_DEVICE).await?;
        let mut profiles = instance.profiles().await?;
        profiles.sort_by_key(ProfileRecord::key);
        let sharing: Vec<String> = profiles
            .iter()
            .filter(|other| other.mnemonic_index == profile.mnemonic_index)
            .map(ProfileRecord::display_name)
            .collect();

        eprintln!(
            "Anyone who sees this phrase can take the funds of: {}.",
            sharing.join(", ")
        );
        if !input.confirm(&format!(
            "Show the recovery phrase of {}? [y/N] ",
            profile.display_name()
        ))? {
            eprintln!("Not shown.");
            return Ok(());
        }

        let phrase = instance.recovery_phrase(&profile).await?;
        println!();
        println!("{}", phrase.as_str());
        println!();
        println!("Store it offline, then clear your terminal scrollback.");
        Ok(())
    }
}
