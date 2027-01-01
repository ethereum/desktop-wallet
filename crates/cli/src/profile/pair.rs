use clap::Args;
use edw_core::keyring::RegisteredSigner;
use edw_qr::QrError;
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
}

struct QrCodes;

impl PairArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let input = global.input();
        if input != Input::Terminal {
            return Err(failure::usage("profile pair only runs at a terminal"));
        }
        let instance = global.open().await?;
        let name = prompt_profile_name(self.name.clone(), input)?;
        instance.check_external_profile_name(name.clone()).await?;
        let pairing = pair(&[0], &QrCodes).await?;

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
impl Transport for QrCodes {
    async fn exchange(&self, request: &[u8]) -> Result<Vec<u8>, ExternalSignerError> {
        let code = edw_qr::render(request).map_err(transport_error)?;
        eprintln!("Scan this code with the external signer:\n\n{code}\n");
        Input::Terminal
            .line("Press Enter, then hold the signer's reply up to the camera. ")
            .map_err(|error| ExternalSignerError::Transport(error.into()))?;
        Ok(edw_qr::scan().map_err(transport_error)?.into_bytes())
    }
}

fn transport_error(error: QrError) -> ExternalSignerError {
    ExternalSignerError::Transport(error.into())
}
