use std::fmt;

use clap::Args;
use serde::Serialize;

use crate::{
    global_args::GlobalArgs,
    profile::{ProfileArg, ProfileSummary, ScannedAddress, scan_on},
    report::Report,
    spend::connect_seed_device,
};

#[derive(Args, Debug)]
pub struct RescanArgs {
    #[command(flatten)]
    profile: ProfileArg,
}

#[derive(Serialize)]
struct RescanReport {
    profile: ProfileSummary,
    added: Vec<ScannedAddress>,
}

impl RescanArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let profile = self.profile.resolve(&instance, global.input()).await?;
        let endpoint = instance.rpc().await?;
        let (scan, first) = if let Some(external) = instance.external_signer(&profile).await? {
            let device = connect_seed_device(&external).await?;
            let scan = scan_on(
                &instance,
                &profile,
                Some(device.as_ref()),
                endpoint.as_ref(),
            )
            .await?;
            let first = device.standard_address(0, profile.profile_index).await?;
            (scan, first)
        } else {
            let scan = scan_on(&instance, &profile, None, endpoint.as_ref()).await?;
            let first = instance.standard_address(&profile, 0).await?;
            (scan, first)
        };
        let added = instance
            .add_scanned_address_vaults(&profile, Some(&scan), first)
            .await?;
        RescanReport {
            profile: ProfileSummary::new(&profile),
            added: added.into_iter().map(ScannedAddress::from).collect(),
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
                .map(|added| format!("{}: {}", added.index, added.address))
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
