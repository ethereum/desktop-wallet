use std::{
    fmt,
    io::{self, IsTerminal, Read},
    path::PathBuf,
    time::Duration,
};

use alloy_primitives::Address;
use anyhow::Context;
use clap::{ArgGroup, Args, Subcommand};
use edw_core::{
    external_signer::{ExternalSigner, SeedDevice},
    instance::{Instance, InstanceError},
    mnemonic::{MnemonicError, scan::EoaScan},
    network::NetworkEndpoint,
    profile::ProfileRecord,
    signer::ledger::LedgerDevice,
};
use serde::Serialize;
use zeroize::Zeroizing;

use crate::{
    GlobalArgs, failure,
    input::{Choice, Input},
    report::Report,
    secret_file,
    session::SessionFile,
    spend::{Keys, ensure_phrase},
    unlock,
};

const ON_DEVICE: &str = "which keeps its recovery phrase on the device";

const PHRASE_MAX_BYTES: u64 = 4096;
/// kohaku-rs's recovery gap when none is given, which it does not export.
const DEFAULT_TORNADO_GAP_LIMIT: u64 = 20;

struct Imported {
    profile: ProfileRecord,
    keys: Keys,
    next_unused: Option<u32>,
    added: Vec<(u32, Address)>,
}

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
    /// Forget unmined Tornado deposit reservations after syncing their pools. Use after a failed shield; a later mined deposit can be recovered by rescan.
    ClearPending(ClearPendingArgs),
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

#[derive(Args, Debug)]
pub struct ListArgs {}

#[derive(Args, Debug)]
#[command(group = ArgGroup::new("phrase").args(["new_phrase", "phrase_of"]))]
pub struct NewArgs {
    /// Exclude extended Tornado pools for this profile.
    #[arg(long)]
    no_extended_pools: bool,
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

#[derive(Args, Debug)]
pub struct ImportArgs {
    /// Exclude extended Tornado pools for this profile.
    #[arg(long)]
    no_extended_pools: bool,
    /// Consecutive unused Tornado nonces to scan (default 20). Increase after abandoned preparations.
    #[arg(long, hide_short_help = true, value_parser = clap::value_parser!(u64).range(1..))]
    tornado_gap_limit: Option<u64>,
    /// A name to select the profile by. Prompted for at a terminal.
    #[arg(long)]
    name: Option<String>,
    /// Read the recovery phrase from this file instead of stdin. It must be owned by you with
    /// mode 0400 or 0600.
    #[arg(long, value_name = "PATH")]
    phrase_file: Option<PathBuf>,
    /// Create the profile on a connected Ledger instead of a recovery phrase. Unlock it and
    /// open EDW Signer first.
    #[arg(long, conflicts_with = "phrase_file")]
    ledger: bool,
    /// Profile index to create. Defaults to 0.
    #[arg(long, hide_short_help = true, default_value_t = 0)]
    index: u32,
}

#[derive(Args, Debug)]
pub struct RenameArgs {
    /// New name. Pass `-` or an empty string to clear it.
    new_name: String,
    #[command(flatten)]
    profile: ProfileArg,
}

#[derive(Args, Debug)]
pub struct RescanArgs {
    /// Consecutive unused Tornado nonces to scan (default 20). Increase for seed-only recovery.
    #[arg(long, hide_short_help = true, value_parser = clap::value_parser!(u64).range(1..))]
    tornado_gap_limit: Option<u64>,
    #[command(flatten)]
    profile: ProfileArg,
}

#[derive(Args, Debug)]
pub struct ClearPendingArgs {
    #[command(flatten)]
    profile: ProfileArg,
    /// Clear only this Tornado note nonce. Omit to clear all unmined reservations.
    #[arg(long)]
    nonce: Option<u64>,
}

#[derive(Args, Debug)]
pub struct RevealPhraseArgs {
    #[command(flatten)]
    profile: ProfileArg,
}

#[derive(Serialize)]
pub struct ProfileSummary {
    mnemonic_index: u32,
    profile_index: u32,
    name: Option<String>,
    use_extended_pools: bool,
    #[serde(skip)]
    display_name: String,
}

#[derive(Serialize)]
struct ProfileListReport {
    profiles: Vec<ProfileSummary>,
}

#[derive(Serialize)]
struct NewReport {
    profile: ProfileSummary,
    new_phrase: bool,
    /// Unspent Tornado notes recovered when the profile reuses a stored phrase.
    tornado_notes: Option<u32>,
}

#[derive(Serialize)]
struct ScannedAddress {
    index: u32,
    address: String,
}

#[derive(Serialize)]
struct ImportReport {
    profile: ProfileSummary,
    addresses: Vec<ScannedAddress>,
    next_unused: Option<u32>,
    /// Unspent Tornado notes recovered, or `None` when the scan failed or did not run.
    tornado_notes: Option<u32>,
}

#[derive(Serialize)]
struct RescanReport {
    profile: ProfileSummary,
    added: Vec<ScannedAddress>,
    /// Unspent Tornado notes recovered, or `None` when the scan failed or did not run.
    tornado_notes: Option<u32>,
}

#[derive(Serialize)]
struct ClearPendingReport {
    profile: ProfileSummary,
    cleared: Vec<PendingNote>,
}

#[derive(Serialize)]
struct PendingNote {
    nonce: u64,
    pool: String,
}

#[derive(Serialize)]
struct RenameReport {
    profile: ProfileSummary,
}

impl ProfileSummary {
    pub async fn load(instance: &Instance, profile: &ProfileRecord) -> anyhow::Result<Self> {
        Ok(Self {
            mnemonic_index: profile.mnemonic_index,
            profile_index: profile.profile_index,
            name: profile.name.clone(),
            use_extended_pools: instance.profile_use_extended_pools(profile).await?,
            display_name: profile.display_name(),
        })
    }
}

impl fmt::Display for ProfileSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display_name)?;
        if !self.use_extended_pools {
            write!(f, " (canonical pools only)")?;
        }
        Ok(())
    }
}

impl Report for ProfileListReport {
    const KIND: &'static str = "edw/profile-list";
    const VERSION: u32 = 2;
}

impl fmt::Display for ProfileListReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.profiles.is_empty() {
            return write!(
                f,
                "No profiles. Create one with `edw profile new` or `edw profile import`."
            );
        }
        let names: Vec<String> = self.profiles.iter().map(ToString::to_string).collect();
        write!(f, "{}", names.join("\n"))
    }
}

impl Report for NewReport {
    const KIND: &'static str = "edw/profile-new";
    const VERSION: u32 = 3;
}

impl fmt::Display for NewReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Created profile {}.", self.profile)?;
        write_tornado_count(f, self.tornado_notes)
    }
}

impl Report for ImportReport {
    const KIND: &'static str = "edw/profile-import";
    const VERSION: u32 = 3;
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
        write_tornado_count(f, self.tornado_notes)
    }
}

impl Report for RescanReport {
    const KIND: &'static str = "edw/profile-rescan";
    const VERSION: u32 = 3;
}

impl Report for ClearPendingReport {
    const KIND: &'static str = "edw/profile-clear-pending";
    const VERSION: u32 = 1;
}

impl fmt::Display for ClearPendingReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Cleared {} unmined Tornado deposit reservation(s) for {}.",
            self.cleared.len(),
            self.profile
        )?;
        for note in &self.cleared {
            write!(f, "\nnonce {}  {}", note.nonce, note.pool)?;
        }
        Ok(())
    }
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
        write_tornado_count(f, self.tornado_notes)
    }
}

impl Report for RenameReport {
    const KIND: &'static str = "edw/profile-rename";
    const VERSION: u32 = 2;
}

impl fmt::Display for RenameReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Renamed profile to {}.", self.profile)
    }
}

impl Command {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        match self {
            Self::List(args) => args.run(global).await,
            Self::New(args) => args.run(global).await,
            Self::Import(args) => args.run(global).await,
            Self::Rescan(args) => args.run(global).await,
            Self::ClearPending(args) => args.run(global).await,
            Self::Rename(args) => args.run(global).await,
            Self::RevealPhrase(args) => args.run(global).await,
        }
    }
}

impl ListArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let mut profiles = instance.profiles().await?;
        profiles.sort_by_key(ProfileRecord::key);
        let mut summaries = Vec::new();
        for profile in &profiles {
            summaries.push(ProfileSummary::load(&instance, profile).await?);
        }
        ProfileListReport {
            profiles: summaries,
        }
        .emit(global.mode())
    }
}

impl NewArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let input = global.input();
        let shared = if self.new_phrase {
            None
        } else if let Some(selector) = &self.phrase_of {
            let profile = instance.profile(selector).await?;
            ensure_phrase(&instance, &profile, ON_DEVICE).await?;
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
        if self.no_extended_pools {
            instance
                .set_profile_use_extended_pools(&profile, false)
                .await?;
        }
        // A new phrase has never been used, but another wallet may have used a stored one.
        let scan = if shared.is_some() {
            scan(&instance, &profile, None).await
        } else {
            None
        };
        let first = instance.standard_address(&profile, 0).await?;
        instance
            .add_scanned_address_vaults(&profile, scan.as_ref(), first)
            .await?;
        // A brand-new phrase has no deposits to find. A stored phrase might.
        let tornado_notes = if shared.is_some() {
            let keys = Keys::open(&instance, &profile).await?;
            recover_tornado(&instance, &profile, &keys, None).await
        } else {
            None
        };
        NewReport {
            profile: ProfileSummary::load(&instance, &profile).await?,
            new_phrase: shared.is_none(),
            tornado_notes,
        }
        .emit(global.mode())
    }
}

impl ImportArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let input = global.input();
        let imported = if self.ledger {
            self.import_ledger(&instance, input).await
        } else {
            self.import_phrase(&instance, input).await
        };
        let Imported {
            profile,
            keys,
            next_unused,
            added,
        } = match imported {
            Ok(imported) => imported,
            Err(error) => {
                return Err(stored_seed_hint(
                    error,
                    &instance.profiles().await?,
                    self.index,
                ));
            }
        };
        let addresses = added
            .iter()
            .map(|(index, address)| ScannedAddress {
                index: *index,
                address: address.to_string(),
            })
            .collect();
        let tornado_notes =
            recover_tornado(&instance, &profile, &keys, self.tornado_gap_limit).await;
        ImportReport {
            profile: ProfileSummary::load(&instance, &profile).await?,
            addresses,
            next_unused,
            tornado_notes,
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
        self.apply_pool_choice(instance, &profile).await?;
        let scan = scan(instance, &profile, None).await;
        let first = instance.standard_address(&profile, 0).await?;
        let added = instance
            .add_scanned_address_vaults(&profile, scan.as_ref(), first)
            .await?;
        let keys = Keys::open(instance, &profile).await?;
        Ok(Imported {
            profile,
            keys,
            next_unused: scan.map(|scan| scan.next_unused),
            added,
        })
    }

    async fn import_ledger(
        &self,
        instance: &Instance,
        input: Input,
    ) -> Result<Imported, anyhow::Error> {
        let name = prompt_profile_name(self.name.clone(), input)?;
        eprintln!("Connecting to the Ledger...");
        let device = LedgerDevice::connect().await?;
        let identity = device.identity().await?;
        let first = device.standard_address(0, self.index).await?;
        eprintln!(
            "Each Tornado note's secret comes from a Ledger signature, which reaches this \
             computer whenever the note is shielded, spent, or recovered. Anyone who obtains a \
             note's signature can spend that note."
        );
        let (_, profile) = instance
            .import_external_profile(ExternalSigner::Ledger { identity }, self.index, name)
            .await?;
        self.apply_pool_choice(instance, &profile).await?;
        let scan = scan(instance, &profile, Some(&device)).await;
        let added = instance
            .add_scanned_address_vaults(&profile, scan.as_ref(), first)
            .await?;
        Ok(Imported {
            profile,
            keys: Keys::Device(Box::new(device)),
            next_unused: scan.map(|scan| scan.next_unused),
            added,
        })
    }

    async fn apply_pool_choice(
        &self,
        instance: &Instance,
        profile: &ProfileRecord,
    ) -> Result<(), anyhow::Error> {
        if self.no_extended_pools {
            instance
                .set_profile_use_extended_pools(profile, false)
                .await?;
        }
        Ok(())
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

impl RescanArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let profile = self.profile.resolve(&instance, global.input()).await?;
        let endpoint = instance.rpc().await?;
        let keys = Keys::open(&instance, &profile).await?;
        let added = if let Keys::Device(device) = &keys {
            let scan = scan_on(
                &instance,
                &profile,
                Some(device.as_ref()),
                endpoint.as_ref(),
            )
            .await?;
            let first = device.standard_address(0, profile.profile_index).await?;
            instance
                .add_scanned_address_vaults(&profile, Some(&scan), first)
                .await?
        } else {
            let scan = scan_on(&instance, &profile, None, endpoint.as_ref()).await?;
            let first = instance.standard_address(&profile, 0).await?;
            instance
                .add_scanned_address_vaults(&profile, Some(&scan), first)
                .await?
        };
        let tornado_notes =
            recover_tornado(&instance, &profile, &keys, self.tornado_gap_limit).await;
        RescanReport {
            profile: ProfileSummary::load(&instance, &profile).await?,
            added: added
                .iter()
                .map(|(index, address)| ScannedAddress {
                    index: *index,
                    address: address.to_string(),
                })
                .collect(),
            tornado_notes,
        }
        .emit(global.mode())
    }
}

impl ClearPendingArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let profile = self.profile.resolve(&instance, global.input()).await?;
        let endpoint = instance.rpc().await?;
        let notes = instance.open_tornado_notes(&profile, endpoint).await?;
        eprintln!("Syncing Tornado pools before clearing unmined reservations...");
        let cleared = notes
            .clear_pending(self.nonce)
            .await?
            .into_iter()
            .map(|note| PendingNote {
                nonce: note.nonce,
                pool: note.pool.id(),
            })
            .collect();
        ClearPendingReport {
            profile: ProfileSummary::load(&instance, &profile).await?,
            cleared,
        }
        .emit(global.mode())
    }
}

impl RenameArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let profile = self
            .profile
            .resolve_by_key(&instance, global.input())
            .await?;
        let record = instance
            .set_profile_name(
                profile.mnemonic_index,
                profile.profile_index,
                Some(self.new_name.clone()),
            )
            .await?;
        RenameReport {
            profile: ProfileSummary::load(&instance, &record).await?,
        }
        .emit(global.mode())
    }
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

        let input = Input::Terminal;
        let data_dir = global.data_dir();
        let network = match SessionFile::runtime().load_if_present().await {
            Some(session) if session.data_dir == data_dir.path() => session.network,
            _ => unlock::choose_network(&data_dir, input)?,
        };
        // An unlocked session alone must not be enough to read the phrase.
        let password = input
            .secret("Decryption password: ")?
            .filter(|password| !password.is_empty())
            .ok_or_else(|| failure::locked("no decryption password"))?;
        let instance = Instance::open(&data_dir, network, password.as_bytes()).await?;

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

/// Recovers Tornado notes on the current chain, or warns on stderr and returns `None` when the
/// scan fails.
async fn recover_tornado(
    instance: &Instance,
    profile: &ProfileRecord,
    keys: &Keys,
    gap_limit: Option<u64>,
) -> Option<u32> {
    let recovered: Result<u32, anyhow::Error> = async {
        let endpoint = instance.rpc().await?;
        let vault = crate::spend::open_vault(instance, profile, keys, endpoint).await?;
        eprintln!("Recovering Tornado notes...");
        keys.confirm_on_device(&format!(
            "1 note request per nonce, until {} nonces in a row are unused",
            gap_limit.unwrap_or(DEFAULT_TORNADO_GAP_LIMIT)
        ));
        recover_chain(&vault, gap_limit).await
    }
    .await;
    match recovered {
        Ok(count) => Some(count),
        Err(error) => {
            eprintln!("The Tornado scan failed: {}", failure::describe(&error));
            None
        }
    }
}

async fn recover_chain<S: alloy_signer::Signer + Send + Sync>(
    vault: &edw_core::vault::tornadocash::TornadoVault<S>,
    gap_limit: Option<u64>,
) -> Result<u32, anyhow::Error> {
    let recovery = vault.recover_chain_with_gap_and_progress(gap_limit, |index, total, pool| {
        eprintln!("Syncing Tornado pool {index}/{total}: {pool}");
    });
    tokio::pin!(recovery);
    let mut heartbeat = tokio::time::interval(Duration::from_secs(30));
    heartbeat.tick().await;
    let count = loop {
        tokio::select! {
            result = &mut recovery => break result?,
            _ = heartbeat.tick() => eprintln!("Still recovering Tornado notes..."),
        }
    };
    Ok(u32::try_from(count)?)
}

fn tornado_count_line(count: u32) -> String {
    match count {
        0 => "no unspent tornado notes".to_string(),
        1 => "1 unspent tornado note".to_string(),
        count => format!("{count} unspent tornado notes"),
    }
}

fn write_tornado_count(f: &mut fmt::Formatter<'_>, count: Option<u32>) -> fmt::Result {
    match count {
        Some(count) => write!(f, "\n{}", tornado_count_line(count)),
        None => Ok(()),
    }
}

/// Scans `profile`'s addresses, read from `device` when given, or `None` if the scan fails.
///
/// On failure, warns on stderr that only address 0 gets an address vault.
async fn scan(
    instance: &Instance,
    profile: &ProfileRecord,
    device: Option<&dyn SeedDevice>,
) -> Option<EoaScan> {
    let scan = match instance.rpc().await.map_err(anyhow::Error::from) {
        Ok(endpoint) => scan_on(instance, profile, device, endpoint.as_ref()).await,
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
    fn a_stored_seed_points_at_rescan_on_its_profile() {
        let profiles = [
            ProfileRecord::new(0, 0, Some("phrase".to_string())),
            ProfileRecord::new(1, 0, Some("my ledger".to_string())),
            ProfileRecord::new(1, 2, Some("ledger".to_string())),
        ];
        let stored = InstanceError::Mnemonic(MnemonicError::DuplicateSigner { index: 1 });

        let error = stored_seed_hint(stored.into(), &profiles, 2);

        assert!(
            error
                .to_string()
                .ends_with("run `edw profile rescan -p ledger`")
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
        let profiles = [ProfileRecord::new(1, 0, Some("ledger".to_string()))];
        let stored = InstanceError::Mnemonic(MnemonicError::DuplicateSigner { index: 1 });

        let error = stored_seed_hint(stored.into(), &profiles, 3);

        assert_eq!(error.to_string(), "this signer is already stored");
    }

    #[test]
    fn a_profile_name_unsafe_in_a_shell_is_given_by_key() {
        let profiles = [ProfileRecord::new(1, 0, Some("my ledger".to_string()))];
        let stored = InstanceError::Mnemonic(MnemonicError::DuplicateSigner { index: 1 });

        let error = stored_seed_hint(stored.into(), &profiles, 0);

        assert!(
            error
                .to_string()
                .ends_with("run `edw profile rescan -p 1/0`")
        );
    }

    #[test]
    fn creation_and_import_accept_opt_out_but_default_to_extended() {
        use clap::Parser;
        for command in ["new", "import"] {
            for opt_out in [false, true] {
                let mut args = vec!["edw", "profile", command];
                if opt_out {
                    args.push("--no-extended-pools");
                }
                let cli = crate::Cli::try_parse_from(args).expect("valid profile arguments");
                let crate::Command::Profile(profile) = cli.command else {
                    panic!("profile command")
                };
                let selected = match profile {
                    Command::New(args) => args.no_extended_pools,
                    Command::Import(args) => args.no_extended_pools,
                    _ => panic!("creation command"),
                };
                assert_eq!(selected, opt_out);
            }
        }
        assert!(crate::Cli::try_parse_from(["edw", "shield", "--no-extended-pools"]).is_err());
    }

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
        let commands: [&[&str]; 12] = [
            &["balance"],
            &["receive"],
            &["shield"],
            &["unshield"],
            &["transfer"],
            &["asset", "list"],
            &["asset", "add", "DAI"],
            &["asset", "remove", "DAI"],
            &["profile", "rescan"],
            &["profile", "clear-pending"],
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

    #[test]
    fn a_recorded_profile_starting_with_a_hyphen_parses_back() {
        use clap::Parser;
        let args = ["edw", "profile", "rescan"]
            .map(String::from)
            .into_iter()
            .chain(crate::input::flag_words("--profile", "-p".to_string()));
        let cli = crate::Cli::try_parse_from(args).expect("valid profile arguments");
        let crate::Command::Profile(Command::Rescan(args)) = cli.command else {
            panic!("rescan command")
        };
        assert_eq!(args.profile.selector.as_deref(), Some("-p"));
    }

    #[test]
    fn tornado_count_names_how_many_notes_were_found() {
        assert_eq!(tornado_count_line(0), "no unspent tornado notes");
        assert_eq!(tornado_count_line(1), "1 unspent tornado note");
        assert_eq!(tornado_count_line(3), "3 unspent tornado notes");
    }
}
