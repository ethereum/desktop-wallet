use std::{io::IsTerminal, process::ExitCode};

use clap::Parser;
use edw_cli::Cli;
use tracing_subscriber::{filter::filter_fn, layer::SubscriberExt, util::SubscriberInitExt};

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();

    let filter = tracing_subscriber::EnvFilter::builder()
        .with_default_directive(cli.log_level().into())
        .from_env_lossy();
    // The Ledger crates log raw signatures, which spend notes, so no RUST_LOG directive may reach them.
    let quiet_ledger = filter_fn(|metadata| !is_ledger_target(metadata.target()));
    // stdout carries only command output, which `--non-interactive` promises is one JSON document.
    let output = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal());
    tracing_subscriber::registry()
        .with(filter)
        .with(quiet_ledger)
        .with(output)
        .init();

    match cli.run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => cli.fail(&error),
    }
}

fn is_ledger_target(target: &str) -> bool {
    ["coins_ledger", "alloy_signer_ledger"]
        .iter()
        .any(|ledger| {
            target
                .strip_prefix(ledger)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ledger_modules_are_quiet_and_their_namesakes_are_not() {
        assert!(is_ledger_target("alloy_signer_ledger::signer"));
        assert!(is_ledger_target("coins_ledger"));
        assert!(!is_ledger_target("alloy_signer"));
        assert!(!is_ledger_target("coins_ledgers"));
    }
}
