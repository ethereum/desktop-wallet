use std::{
    fs,
    path::{Path, PathBuf},
};

use clap::Args;
use edw_core::keyring::RegisteredSigner;
use edw_signer_external::{ExternalSignerError, Transport, pair};

use crate::{
    failure,
    global_args::GlobalArgs,
    input::Input,
    profile::{add_used_address_vaults, prompt_profile_name},
};

#[derive(Args, Debug)]
pub struct PairArgs {
    /// A name to select the profile by. Prompted for at a terminal.
    #[arg(long)]
    name: Option<String>,
    /// Read the signer's reply from this file, once you have saved it there.
    #[arg(long, value_name = "PATH")]
    reply_file: PathBuf,
}

struct ReplyFile<'a>(&'a Path);

impl PairArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let input = global.input();
        if input != Input::Terminal {
            return Err(failure::usage("profile pair only runs at a terminal"));
        }
        let instance = global.open().await?;
        let name = prompt_profile_name(self.name.clone(), input)?;
        instance.check_external_profile_name(name.clone()).await?;
        let pairing = pair(&[0], &ReplyFile(&self.reply_file)).await?;

        eprintln!(
            "The first address of this seed is {}.",
            pairing.seed_identity()
        );
        if !input.confirm("Does the external signer show the same address? [y/N] ")? {
            eprintln!("Not paired.");
            return Ok(());
        }
        let profile = instance
            .import_external_profile(RegisteredSigner::Edw(pairing.into()), name)
            .await?;
        add_used_address_vaults(&instance, &profile).await?;
        println!("Paired as profile {}.", profile.display_name());
        Ok(())
    }
}

#[async_trait::async_trait]
impl Transport for ReplyFile<'_> {
    async fn exchange(&self, request: &[u8]) -> Result<Vec<u8>, ExternalSignerError> {
        eprintln!("Give this request to the external signer:");
        eprintln!();
        eprintln!("{}", String::from_utf8_lossy(request));
        eprintln!();
        let path = self.0.display();
        loop {
            Input::Terminal
                .line(&format!("Save its reply to {path}, then press Enter. "))
                .map_err(|error| ExternalSignerError::Transport(error.into()))?;
            match fs::read(self.0) {
                Ok(reply) => return Ok(reply),
                Err(error) => eprintln!("Could not read {path}: {error}"),
            }
        }
    }
}
