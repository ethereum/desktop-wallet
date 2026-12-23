use std::path::PathBuf;

use clap::Args;
use clap_verbosity_flag::{Verbosity, WarnLevel};
use edw_core::instance::{DataDir, Instance};

use crate::{input::Input, report::Mode, unlock};

#[derive(Args)]
pub struct GlobalArgs {
    #[arg(long, global = true, env = "EDW_DATA_DIR", default_value_os_t = default_data_dir())]
    data_dir: PathBuf,
    /// Never prompt, and print one JSON document on stdout. Anything a command needs must come
    /// from flags, the environment, the session, or piped stdin.
    #[arg(long, global = true, visible_alias = "porcelain")]
    pub non_interactive: bool,
    #[command(flatten)]
    pub verbosity: Verbosity<WarnLevel>,
}

impl GlobalArgs {
    pub fn data_dir(&self) -> DataDir {
        DataDir::new(&self.data_dir)
    }

    pub const fn mode(&self) -> Mode {
        if self.non_interactive {
            Mode::Json
        } else {
            Mode::Human
        }
    }

    pub fn input(&self) -> Input {
        Input::detect(self.non_interactive)
    }

    /// Opens the session's instance, else unlocks it from `EDW_DECRYPTION_PASSWORD` or a terminal
    /// prompt, keeping a session for the prompt. Piped stdin is left to the command's fields.
    pub async fn open(&self) -> anyhow::Result<Instance> {
        unlock::open(self.input(), &self.data_dir()).await
    }
}

fn default_data_dir() -> PathBuf {
    std::env::home_dir().map_or_else(|| PathBuf::from("./.edw/"), |home| home.join(".edw"))
}
