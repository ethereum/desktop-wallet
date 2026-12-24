use std::fmt;

use clap::Args;
use serde::Serialize;

use crate::{
    global_args::GlobalArgs,
    profile::{ProfileArg, ProfileSummary},
    report::Report,
};

#[derive(Args, Debug)]
pub struct RenameArgs {
    /// New name. Pass `-` or an empty string to clear it.
    new_name: String,
    #[command(flatten)]
    profile: ProfileArg,
}

#[derive(Serialize)]
struct RenameReport {
    profile: ProfileSummary,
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
            profile: ProfileSummary::new(&record),
        }
        .emit(global.mode())
    }
}

impl Report for RenameReport {
    const KIND: &'static str = "edw/profile-rename";
    const VERSION: u32 = 3;
}

impl fmt::Display for RenameReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Renamed profile to {}.", self.profile)
    }
}
