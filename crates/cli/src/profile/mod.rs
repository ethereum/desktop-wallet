use std::{fmt, time::Duration};

use alloy_primitives::Address;
use clap::{Args, Subcommand};
use edw_core::{
    external_signer::SeedDevice, instance::Instance, mnemonic::scan::EoaScan,
    profile::ProfileRecord,
};
use edw_network::NetworkEndpoint;
use serde::Serialize;

use crate::{
    GlobalArgs, failure,
    input::{Choice, Input},
    profile::{
        import::ImportArgs, list::ListArgs, new::NewArgs, rename::RenameArgs, rescan::RescanArgs,
        reveal_phrase::RevealPhraseArgs,
    },
};

mod import;
mod list;
mod new;
mod rename;
mod rescan;
mod reveal_phrase;

const ON_DEVICE: &str = "which keeps its recovery phrase on the device";

#[derive(Subcommand)]
pub enum Command {
    /// List profiles.
    List(ListArgs),
    /// Create a profile on a new recovery phrase, or on one another profile uses.
    New(NewArgs),
    /// Create a profile from an existing recovery phrase.
    Import(ImportArgs),
    /// Scan a profile's addresses again and add an address vault for each one it is missing.
    Rescan(RescanArgs),
    /// Set or clear a profile's optional name.
    Rename(RenameArgs),
    /// Show the recovery phrase behind a profile. Runs only at a terminal.
    RevealPhrase(RevealPhraseArgs),
}

#[derive(Args, Debug)]
pub struct ProfileArg {
    /// Profile as `mnemonic/profile` or a unique name. Prompted for when more than one exists.
    #[arg(short = 'p', long = "profile", value_name = "PROFILE")]
    selector: Option<String>,
}

#[derive(Serialize)]
pub struct ProfileSummary {
    mnemonic_index: u32,
    profile_index: u32,
    name: Option<String>,
    #[serde(skip)]
    display_name: String,
}

#[derive(Serialize)]
struct ScannedAddress {
    index: u32,
    address: String,
}

impl ProfileSummary {
    pub fn new(profile: &ProfileRecord) -> Self {
        Self {
            mnemonic_index: profile.mnemonic_index,
            profile_index: profile.profile_index,
            name: profile.name.clone(),
            display_name: profile.display_name(),
        }
    }
}

impl fmt::Display for ProfileSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display_name)
    }
}

impl From<(u32, Address)> for ScannedAddress {
    fn from((index, address): (u32, Address)) -> Self {
        Self {
            index,
            address: address.to_string(),
        }
    }
}

impl Command {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        match self {
            Self::List(args) => args.run(global).await,
            Self::New(args) => args.run(global).await,
            Self::Import(args) => args.run(global).await,
            Self::Rescan(args) => args.run(global).await,
            Self::Rename(args) => args.run(global).await,
            Self::RevealPhrase(args) => args.run(global).await,
        }
    }
}

impl ProfileArg {
    /// The named profile, else the only one, else the one picked at a terminal.
    pub async fn resolve(
        &self,
        instance: &Instance,
        input: Input,
    ) -> Result<ProfileRecord, anyhow::Error> {
        self.select(instance, input, instance.profiles().await?, selector_of)
            .await
    }

    /// As [`Self::resolve`], offering only the profiles on a recovery phrase.
    pub async fn resolve_phrase_profile(
        &self,
        instance: &Instance,
        input: Input,
    ) -> Result<ProfileRecord, anyhow::Error> {
        let profiles = phrase_profiles(instance).await?;
        if profiles.is_empty() && self.selector.is_none() && !instance.profiles().await?.is_empty()
        {
            return Err(failure::usage(format!(
                "every profile is on a hardware wallet, {ON_DEVICE}"
            )));
        }
        self.select(instance, input, profiles, selector_of).await
    }

    /// As [`Self::resolve`], recording a pick by `mnemonic/profile`, which survives a rename.
    pub async fn resolve_by_key(
        &self,
        instance: &Instance,
        input: Input,
    ) -> Result<ProfileRecord, anyhow::Error> {
        self.select(instance, input, instance.profiles().await?, |profile, _| {
            key_of(profile)
        })
        .await
    }

    async fn select(
        &self,
        instance: &Instance,
        input: Input,
        mut profiles: Vec<ProfileRecord>,
        recorded: impl Fn(&ProfileRecord, &[ProfileRecord]) -> String,
    ) -> Result<ProfileRecord, anyhow::Error> {
        if let Some(selector) = &self.selector {
            return Ok(instance.profile(selector).await?);
        }
        profiles.sort_by_key(ProfileRecord::key);
        match profiles.as_slice() {
            [] => anyhow::bail!(
                "no profiles; create one with `edw profile new` or `edw profile import`"
            ),
            [only] => {
                input.imply("--profile", Some(recorded(only, &profiles)));
                Ok(only.clone())
            }
            several => {
                let choices: Vec<Choice> = several
                    .iter()
                    .map(|profile| {
                        Choice::new(
                            profile.display_name(),
                            "--profile",
                            recorded(profile, several),
                        )
                    })
                    .collect();
                let choice = input
                    .choose("Select a profile:", &choices)?
                    .ok_or_else(|| failure::usage("pass --profile <profile>"))?;
                Ok(several[choice].clone())
            }
        }
    }
}

/// Adds an address vault to `profile`, which is on a recovery phrase, for each address in `scan`,
/// or for address 0 when there are none. Returns the ones added.
async fn add_phrase_vaults(
    instance: &Instance,
    profile: &ProfileRecord,
    scan: Option<&EoaScan>,
) -> Result<Vec<(u32, Address)>, anyhow::Error> {
    let first = instance.standard_address(profile, 0).await?;
    Ok(instance
        .add_scanned_address_vaults(profile, scan, first)
        .await?)
}

/// Scans `profile`'s addresses, or `None` if the scan fails.
///
/// On failure, warns on stderr that only address 0 gets an address vault.
async fn scan(instance: &Instance, profile: &ProfileRecord) -> Option<EoaScan> {
    let scan = match instance.rpc().await.map_err(anyhow::Error::from) {
        Ok(endpoint) => scan_on(instance, profile, None, endpoint.as_ref()).await,
        Err(error) => Err(error),
    };
    scan.map_err(|error| {
        eprintln!(
            "The address scan failed, so only address 0 gets an address vault: {}",
            failure::describe(&error)
        );
    })
    .ok()
}

async fn scan_on(
    instance: &Instance,
    profile: &ProfileRecord,
    device: Option<&dyn SeedDevice>,
    endpoint: &dyn NetworkEndpoint,
) -> Result<EoaScan, anyhow::Error> {
    eprintln!("Scanning standard addresses...");
    let scanning = async {
        match device {
            Some(device) => Ok(device
                .scan_standard_eoas(profile.profile_index, endpoint)
                .await?),
            None => Ok(instance.scan_profile(profile, endpoint).await?),
        }
    };
    tokio::pin!(scanning);
    let mut heartbeat = tokio::time::interval(Duration::from_secs(30));
    heartbeat.tick().await;
    loop {
        tokio::select! {
            result = &mut scanning => break result,
            _ = heartbeat.tick() => eprintln!("Still scanning standard addresses..."),
        }
    }
}

/// `explicit` when given, else a name typed at an interactive terminal. Validation is the
/// instance's.
fn prompt_profile_name(
    explicit: Option<String>,
    input: Input,
) -> Result<Option<String>, anyhow::Error> {
    if explicit.is_some() || input != Input::Terminal {
        return Ok(explicit);
    }
    Ok(input
        .ask("--name", "Profile name: ")?
        .filter(|name| !name.is_empty()))
}

async fn phrase_profiles(instance: &Instance) -> Result<Vec<ProfileRecord>, anyhow::Error> {
    let mut profiles = Vec::new();
    for profile in instance.profiles().await? {
        if instance.external_signer(&profile).await?.is_none() {
            profiles.push(profile);
        }
    }
    Ok(profiles)
}

fn selector_of(profile: &ProfileRecord, profiles: &[ProfileRecord]) -> String {
    match &profile.name {
        Some(name)
            if !shaped_like_key(name)
                && profiles
                    .iter()
                    .filter(|other| other.name.as_ref() == Some(name))
                    .count()
                    == 1 =>
        {
            name.clone()
        }
        _ => key_of(profile),
    }
}

fn key_of(profile: &ProfileRecord) -> String {
    format!("{}/{}", profile.mnemonic_index, profile.profile_index)
}

/// Whether `--profile` would read `name` as a `mnemonic/profile` pair before trying it as a name.
fn shaped_like_key(name: &str) -> bool {
    name.split_once('/').is_some_and(|(mnemonic, profile)| {
        mnemonic.parse::<u32>().is_ok() && profile.parse::<u32>().is_ok()
    })
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_name_shaped_like_another_profiles_key_is_replayed_as_its_own_key() {
        let profiles = [
            ProfileRecord::new(1, 0, Some("alice".into())),
            ProfileRecord::new(0, 2, Some("1/0".into())),
        ];
        assert_eq!(selector_of(&profiles[0], &profiles), "alice");
        assert_eq!(selector_of(&profiles[1], &profiles), "0/2");
    }

    #[test]
    fn every_command_on_one_profile_selects_it_with_dash_p() {
        use clap::Parser;
        let commands: [&[&str]; 9] = [
            &["balance"],
            &["receive"],
            &["transfer"],
            &["asset", "list"],
            &["asset", "add", "DAI"],
            &["asset", "remove", "DAI"],
            &["profile", "rescan"],
            &["profile", "rename", "bob"],
            &["profile", "reveal-phrase"],
        ];
        for command in commands {
            let args = std::iter::once(&"edw")
                .chain(command)
                .chain(&["-p", "alice"]);
            assert!(crate::Cli::try_parse_from(args).is_ok(), "{command:?}");
        }
    }
}
