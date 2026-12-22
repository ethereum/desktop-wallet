use std::fmt;

use serde::Serialize;

use crate::{global_args::GlobalArgs, report::Report, session::SessionFile};

#[derive(Serialize)]
struct LockReport {
    was_unlocked: bool,
}

impl Report for LockReport {
    const KIND: &'static str = "edw/lock";
    const VERSION: u32 = 1;
}

pub fn run_lock(global: &GlobalArgs) -> Result<(), anyhow::Error> {
    LockReport {
        was_unlocked: SessionFile::runtime().clear()?,
    }
    .emit(global.mode())
}

impl fmt::Display for LockReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.was_unlocked {
            write!(f, "Locked.")
        } else {
            write!(f, "Not unlocked; nothing to do.")
        }
    }
}
