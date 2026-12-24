use std::{
    fmt,
    io::{self, Read},
    path::PathBuf,
};

use alloy_primitives::Address;
use anyhow::Context;
use clap::Args;
use edw_core::{
    instance::{Instance, InstanceError},
    mnemonic::MnemonicError,
    profile::ProfileRecord,
};
use serde::Serialize;
use zeroize::Zeroizing;

use crate::{
    failure,
    global_args::GlobalArgs,
    input::Input,
    profile::{
        ProfileSummary, ScannedAddress, add_phrase_vaults, key_of, prompt_profile_name, scan,
        selector_of,
    },
    report::Report,
    secret_file,
};

const PHRASE_MAX_BYTES: u64 = 4096;

struct Imported {
    profile: ProfileRecord,
    next_unused: Option<u32>,
    added: Vec<(u32, Address)>,
}

#[derive(Args, Debug)]
pub struct ImportArgs {
    /// A name to select the profile by. Prompted for at a terminal.
    #[arg(long)]
    name: Option<String>,
    /// Read the recovery phrase from this file instead of stdin. It must be owned by you with
    /// mode 0400 or 0600.
    #[arg(long, value_name = "PATH")]
    phrase_file: Option<PathBuf>,
    /// Profile index to create. Defaults to 0.
    #[arg(long, hide_short_help = true, default_value_t = 0)]
    index: u32,
}

#[derive(Serialize)]
struct ImportReport {
    profile: ProfileSummary,
    addresses: Vec<ScannedAddress>,
    next_unused: Option<u32>,
}

impl ImportArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let input = global.input();
        let Imported {
            profile,
            next_unused,
            added,
        } = match self.import_phrase(&instance, input).await {
            Ok(imported) => imported,
            Err(error) => {
                return Err(stored_seed_hint(
                    error,
                    &instance.profiles().await?,
                    self.index,
                ));
            }
        };
        ImportReport {
            profile: ProfileSummary::new(&profile),
            addresses: added.into_iter().map(ScannedAddress::from).collect(),
            next_unused,
        }
        .emit(global.mode())
    }

    async fn import_phrase(
        &self,
        instance: &Instance,
        input: Input,
    ) -> Result<Imported, anyhow::Error> {
        let phrase = self.phrase(input)?;
        eprintln!("Recovery phrase entered; importing profile...");
        let name = prompt_profile_name(self.name.clone(), input)?;
        let (_, profile) = instance.import_profile(phrase, self.index, name).await?;
        let scan = scan(instance, &profile).await;
        let added = add_phrase_vaults(instance, &profile, scan.as_ref()).await?;
        Ok(Imported {
            profile,
            next_unused: scan.map(|scan| scan.next_unused),
            added,
        })
    }

    fn phrase(&self, input: Input) -> Result<Zeroizing<String>, anyhow::Error> {
        if let Some(path) = &self.phrase_file {
            return secret_file::read(path, "recovery phrase", PHRASE_MAX_BYTES);
        }
        if input != Input::Piped {
            return input.secret("Recovery phrase: ")?.ok_or_else(|| {
                failure::usage("no recovery phrase; pass --phrase-file or pipe it on stdin")
            });
        }

        let mut phrase = Zeroizing::new(String::new());
        io::stdin()
            .lock()
            .take(PHRASE_MAX_BYTES + 1)
            .read_to_string(&mut phrase)
            .context("error reading stdin")?;
        if phrase.len() as u64 > PHRASE_MAX_BYTES {
            return Err(failure::usage(format!(
                "the recovery phrase on stdin is too large (maximum {PHRASE_MAX_BYTES} bytes)"
            )));
        }
        Ok(phrase)
    }
}

impl Report for ImportReport {
    const KIND: &'static str = "edw/profile-import";
    const VERSION: u32 = 4;
}

impl fmt::Display for ImportReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Imported profile {}.", self.profile)?;
        if !self.addresses.is_empty() {
            let addresses: Vec<String> = self
                .addresses
                .iter()
                .map(|scanned| format!("{}: {}", scanned.index, scanned.address))
                .collect();
            write!(f, "\nimporting addresses {}", addresses.join(" "))?;
        }
        if let Some(next_unused) = self.next_unused {
            write!(f, "\nnext unused eoa index: {next_unused}")?;
        }
        Ok(())
    }
}

/// Points the re-import of a stored seed at the `edw` command that reaches it at `profile_index`.
fn stored_seed_hint(
    error: anyhow::Error,
    profiles: &[ProfileRecord],
    profile_index: u32,
) -> anyhow::Error {
    let Some(InstanceError::Mnemonic(stored)) = error.downcast_ref::<InstanceError>() else {
        return error;
    };
    let (MnemonicError::DuplicatePhrase { index }
    | MnemonicError::DuplicateSigner { index }
    | MnemonicError::DuplicateSeed { index }) = stored
    else {
        return error;
    };
    let mut holding: Vec<&ProfileRecord> = profiles
        .iter()
        .filter(|profile| profile.mnemonic_index == *index)
        .collect();
    holding.sort_by_key(|profile| (profile.profile_index != profile_index, profile.key()));
    let Some(profile) = holding.first() else {
        return error;
    };
    let selector = shell_selector(profile, profiles);
    if profile.profile_index == profile_index {
        anyhow::anyhow!(
            "{}; it is profile `{}`, so to scan it again, run `edw profile rescan -p {selector}`",
            failure::describe(&error),
            profile.display_name()
        )
    } else if matches!(stored, MnemonicError::DuplicatePhrase { .. }) {
        anyhow::anyhow!(
            "{}; to add profile index {profile_index} on it, run `edw profile new --phrase-of {selector} --index {profile_index}`",
            failure::describe(&error),
        )
    } else {
        error
    }
}

fn shell_selector(profile: &ProfileRecord, profiles: &[ProfileRecord]) -> String {
    Some(selector_of(profile, profiles))
        .filter(|selector| {
            selector
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c))
        })
        .unwrap_or_else(|| key_of(profile))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_seed_points_at_rescan_on_its_profile() {
        let profiles = [
            ProfileRecord::new(0, 0, Some("phrase".to_string())),
            ProfileRecord::new(1, 0, Some("my device".to_string())),
            ProfileRecord::new(1, 2, Some("device".to_string())),
        ];
        let stored = InstanceError::Mnemonic(MnemonicError::DuplicateSigner { index: 1 });

        let error = stored_seed_hint(stored.into(), &profiles, 2);

        assert!(
            error
                .to_string()
                .ends_with("run `edw profile rescan -p device`")
        );
    }

    #[test]
    fn a_stored_phrase_without_the_index_points_at_new_profile() {
        let profiles = [ProfileRecord::new(0, 0, Some("phrase".to_string()))];
        let stored = InstanceError::Mnemonic(MnemonicError::DuplicatePhrase { index: 0 });

        let error = stored_seed_hint(stored.into(), &profiles, 3);

        assert!(
            error
                .to_string()
                .ends_with("run `edw profile new --phrase-of phrase --index 3`")
        );
    }

    #[test]
    fn a_stored_signer_without_the_index_gets_no_command() {
        let profiles = [ProfileRecord::new(1, 0, Some("device".to_string()))];
        let stored = InstanceError::Mnemonic(MnemonicError::DuplicateSigner { index: 1 });

        let error = stored_seed_hint(stored.into(), &profiles, 3);

        assert_eq!(error.to_string(), "this signer is already stored");
    }

    #[test]
    fn a_profile_name_unsafe_in_a_shell_is_given_by_key() {
        let profiles = [ProfileRecord::new(1, 0, Some("my device".to_string()))];
        let stored = InstanceError::Mnemonic(MnemonicError::DuplicateSigner { index: 1 });

        let error = stored_seed_hint(stored.into(), &profiles, 0);

        assert!(
            error
                .to_string()
                .ends_with("run `edw profile rescan -p 1/0`")
        );
    }
}
