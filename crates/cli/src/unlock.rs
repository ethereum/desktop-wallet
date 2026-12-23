use std::fmt;

use clap::Args;
use edw_core::instance::{DataDir, Instance};
use edw_primitives::NetworkId;
use serde::Serialize;
use zeroize::Zeroizing;

use crate::{
    GlobalArgs, failure,
    input::{Choice, Input},
    report::Report,
    session::{self, Session, SessionFile},
};

#[derive(Args, Debug)]
pub struct UnlockArgs {
    /// Network to unlock.
    ///
    /// Valid values are `mainnet`, `sepolia`, `local`, or any numeric network id.
    ///
    /// Default is `mainnet`.
    #[arg(long)]
    network: Option<NetworkId>,
}

#[derive(Serialize)]
struct UnlockReport {
    network: NetworkId,
    created: Option<String>,
    already_unlocked: bool,
    locked: Option<String>,
    session_held: bool,
    #[serde(skip)]
    session_error: Option<String>,
}

impl Report for UnlockReport {
    const KIND: &'static str = "edw/unlock";
    const VERSION: u32 = 2;
}

impl UnlockArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let data_dir = global.data_dir();
        let network_id = match self.network {
            Some(network) => network,
            None if data_dir.instances().is_empty() => NetworkId::MAINNET,
            None => choose_network(global.input(), &data_dir)?,
        };
        let instance_exists = data_dir.has_instance(network_id);
        let sessions = SessionFile::runtime();
        let previous = sessions.load_if_present();
        let previous_network = previous.as_ref().map(|s| s.network);

        let password = if let Some(password) = env_password() {
            password
        } else if let Some(password) = cached_password(network_id, &data_dir).await {
            password
        } else if instance_exists {
            prompt_password(global.input(), "Decryption password: ")?
        } else {
            Self::setup(global.input(), network_id, &data_dir)?
        };

        Instance::open_or_create(&data_dir, network_id, password.as_bytes()).await?;

        let was_same = previous.is_some_and(|s| {
            s.network == network_id && s.data_dir == data_dir.path() && s.password == password
        });
        let session_error = match store_session(&sessions, &data_dir, network_id, password) {
            Ok(()) => None,
            Err(error) => {
                if let Some(previous) = previous_network
                    && let Err(clear_error) = sessions.clear()
                {
                    return Err(clear_error.context(format!(
                        "password accepted, but no session could be held, and the session for {previous} could not be removed, so it is still unlocked"
                    )));
                }
                if global.non_interactive && session::can_hold() {
                    return Err(error.context("password accepted, but no session could be held"));
                }
                Some(failure::describe(&error))
            }
        };
        let held = session_error.is_none();

        UnlockReport {
            network: network_id,
            created: (!instance_exists)
                .then(|| data_dir.instance_dir(network_id).display().to_string()),
            already_unlocked: held && was_same,
            locked: previous_network
                .filter(|previous| held && *previous != network_id)
                .map(|previous| previous.to_string()),
            session_held: held,
            session_error,
        }
        .emit(global.mode())
    }

    fn setup(
        input: Input,
        network_id: NetworkId,
        data_dir: &DataDir,
    ) -> Result<Zeroizing<String>, anyhow::Error> {
        if input == Input::Disabled {
            return Err(failure::locked("input is disabled"));
        }

        eprintln!(
            "No wallet instance exists for network {} at {}.",
            network_id,
            data_dir.instance_dir(network_id).display()
        );
        eprintln!("A decryption password must be set up before anything can be stored.");
        eprintln!("There is no recovery path if it is lost: the data is encrypted under it alone.");

        let password = prompt_password(input, "Decryption password: ")?;

        if input == Input::Terminal {
            // Confirm manually entered passwords
            let confirmation = prompt_password(input, "Confirm decryption password: ")?;

            if password != confirmation {
                return Err(failure::locked("passwords do not match"));
            }
        }

        Ok(password)
    }
}

impl fmt::Display for UnlockReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.already_unlocked {
            writeln!(f, "Already unlocked for {}.", self.network)?;
            return Ok(());
        }

        if let Some(dir) = &self.created {
            writeln!(f, "Encrypted store created at {dir}.")?;
        }

        if let Some(error) = &self.session_error {
            writeln!(
                f,
                "Password accepted, but a session could not be saved: {error}"
            )?;
        }

        if let Some(locked) = &self.locked {
            write!(
                f,
                "Unlocked {}. {locked} is now locked. Run `edw lock` to lock the wallet.",
                self.network
            )?;
            return Ok(());
        }

        write!(
            f,
            "Unlocked {}. Run `edw lock` to lock the wallet.",
            self.network
        )
    }
}

/// Opens an existing instance for a command.
pub async fn open(input: Input, data_dir: &DataDir) -> Result<Instance, anyhow::Error> {
    let sessions = SessionFile::runtime();
    if let Some(session) = sessions.load_if_present()
        && session.data_dir == data_dir.path()
        && let Some(instance) = sessions.open(&session).await?
    {
        return Ok(instance);
    }

    if let Some(password) = env_password() {
        let network = choose_network(input, data_dir)?;
        return Ok(Instance::open(data_dir, network, password.as_bytes()).await?);
    }

    if input != Input::Terminal {
        return Err(failure::locked(if session::can_hold() {
            "wallet is locked; run `edw unlock` or set EDW_DECRYPTION_PASSWORD"
        } else {
            "wallet is locked, and no session can be held here; set EDW_DECRYPTION_PASSWORD"
        }));
    }

    let network = choose_network(input, data_dir)?;
    eprintln!("Wallet is locked; unlocking {network}.");
    let password = prompt_password(input, "Decryption password: ")?;
    let instance = Instance::open(data_dir, network, password.as_bytes()).await?;
    if session::can_hold()
        && let Err(error) = store_session(&sessions, data_dir, network, password)
    {
        eprintln!(
            "Password accepted, but a session could not be saved: {}",
            failure::describe(&error)
        );
    }
    Ok(instance)
}

/// The session's network when it is for `data_dir`, else the one from [`choose_network`].
pub fn session_network(input: Input, data_dir: &DataDir) -> Result<NetworkId, anyhow::Error> {
    match SessionFile::runtime().load_if_present() {
        Some(session) if session.data_dir == data_dir.path() => Ok(session.network),
        _ => choose_network(input, data_dir),
    }
}

/// The only instance under `data_dir`, or the one picked when there are several.
fn choose_network(input: Input, data_dir: &DataDir) -> Result<NetworkId, anyhow::Error> {
    match data_dir.instances().as_slice() {
        [] => anyhow::bail!(
            "no wallet instance at {}; run `edw unlock`",
            data_dir.path().display()
        ),
        [only] => Ok(*only),
        several => {
            let choices: Vec<_> = several
                .iter()
                .map(|network| Choice::unrecorded(network.to_string()))
                .collect();

            let choice = input.choose("Select a network to unlock:", &choices)?;
            let choice = choice.ok_or_else(|| {
                    failure::usage(if session::can_hold() {
                        "several wallet instances exist; run `edw unlock --network <name or id>`"
                    } else {
                        "several wallet instances exist, and with no session here none can be chosen without a terminal; use a data directory that holds one"
                    })
                })?;
            Ok(several[choice])
        }
    }
}

fn env_password() -> Option<Zeroizing<String>> {
    std::env::var("EDW_DECRYPTION_PASSWORD")
        .ok()
        .filter(|p| !p.is_empty())
        .map(Zeroizing::new)
}

async fn cached_password(network_id: NetworkId, data_dir: &DataDir) -> Option<Zeroizing<String>> {
    let sessions = SessionFile::runtime();
    let session = sessions.load_if_present()?;
    if session.network != network_id || session.data_dir != data_dir.path() {
        return None;
    }

    // `open_or_create` repairs or reports any other error.
    if matches!(sessions.open(&session).await, Ok(None)) {
        return None;
    }
    Some(session.password)
}

pub fn prompt_password(input: Input, label: &str) -> Result<Zeroizing<String>, anyhow::Error> {
    input
        .secret(label)?
        .filter(|password| !password.is_empty())
        .ok_or_else(|| failure::locked("no password entered"))
}

fn store_session(
    sessions: &SessionFile,
    data_dir: &DataDir,
    network: NetworkId,
    password: Zeroizing<String>,
) -> Result<(), anyhow::Error> {
    sessions.store(&Session {
        data_dir: data_dir.path().to_path_buf(),
        network,
        password,
    })
}
