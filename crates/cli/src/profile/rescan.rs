use std::fmt;

use clap::Args;
use edw_core::derived_address::DerivedAddress;
use serde::Serialize;

use crate::{
    global_args::GlobalArgs,
    profile::{ProfileArg, ProfileSummary, scan},
    report::Report,
};

#[derive(Args, Debug)]
pub struct RescanArgs {
    #[command(flatten)]
    profile: ProfileArg,
}

#[derive(Serialize)]
struct RescanReport {
    profile: ProfileSummary,
    added: Vec<DerivedAddress>,
}

impl RescanArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let profile = self.profile.resolve(&instance, global.input()).await?;
        let proposed = scan(&instance, &profile).await?;
        let added = instance.add_address_vaults(&profile, proposed).await?;
        RescanReport {
            profile: ProfileSummary::new(&profile),
            added: added.into_iter().map(|vault| vault.inner).collect(),
        }
        .emit(global.mode())
    }
}

impl Report for RescanReport {
    const KIND: &'static str = "edw/profile-rescan";
    const VERSION: u32 = 4;
}

impl fmt::Display for RescanReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Rescanned profile {}.", self.profile)?;
        if self.added.is_empty() {
            write!(f, "\nno new addresses")?;
        } else {
            let addresses: Vec<String> = self
                .added
                .iter()
                .map(|added| format!("{}: {}", added.index(), added.address()))
                .collect();
            write!(f, "\nadded addresses {}", addresses.join(" "))?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    #[test]
    fn a_recorded_profile_starting_with_a_hyphen_parses_back() {
        use clap::Parser;
        let args = ["edw", "profile", "rescan"]
            .map(String::from)
            .into_iter()
            .chain(crate::input::flag_words("--profile", "-p".to_string()));
        let cli = crate::Cli::try_parse_from(args).expect("valid profile arguments");
        let crate::Command::Profile(crate::profile::Command::Rescan(args)) = cli.command else {
            panic!("rescan command")
        };
        assert_eq!(args.profile.selector.as_deref(), Some("-p"));
    }
}
