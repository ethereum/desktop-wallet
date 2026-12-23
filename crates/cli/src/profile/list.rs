use std::fmt;

use clap::Args;
use serde::Serialize;

use crate::{
    global_args::GlobalArgs,
    profile::{ProfileRecord, ProfileSummary},
    report::Report,
};

#[derive(Args, Debug)]
pub struct ListArgs {}

#[derive(Serialize)]
struct ProfileListReport {
    profiles: Vec<ProfileSummary>,
}

impl ListArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let mut profiles = instance.profiles().await?;
        profiles.sort_by_key(ProfileRecord::key);
        let mut summaries = Vec::new();
        for profile in &profiles {
            summaries.push(ProfileSummary::new(profile));
        }
        ProfileListReport {
            profiles: summaries,
        }
        .emit(global.mode())
    }
}

impl Report for ProfileListReport {
    const KIND: &'static str = "edw/profile-list";
    const VERSION: u32 = 3;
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
