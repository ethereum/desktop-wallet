use std::fmt;

use clap::Args;
use edw_core::{
    instance::InstanceError,
    network::{NetworkEndpoint, NetworkEndpointError, NetworkId, RpcConfigKind},
};
use serde::Serialize;

use super::rpc::interval_label;
use crate::{GlobalArgs, report::Report};

#[derive(Args, Debug)]
pub struct NetworkViewArgs {
    /// Query the active RPC for its chain ID and latest block height.
    #[arg(long)]
    status: bool,
}

#[derive(Serialize)]
struct EndpointLine {
    service: String,
    name: Option<String>,
    url: Option<String>,
    active: bool,
    block_range: Option<u64>,
    interval_ms: Option<u64>,
}

#[derive(Serialize)]
struct NetworkViewReport {
    network: String,
    network_id: u64,
    native_asset: String,
    endpoints: Vec<EndpointLine>,
}

#[derive(Serialize)]
struct NetworkStatusReport {
    #[serde(flatten)]
    view: NetworkViewReport,
    chain_id: u64,
    latest_block: u64,
}

impl Report for NetworkStatusReport {
    const KIND: &'static str = "edw/network-status";
    const VERSION: u32 = 1;
}

impl fmt::Display for NetworkStatusReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}", self.view)?;
        writeln!(f, "RPC chain id {}", self.chain_id)?;
        write!(f, "latest block {}", self.latest_block)
    }
}

impl Report for NetworkViewReport {
    const KIND: &'static str = "edw/network-view";
    const VERSION: u32 = 3;
}

impl fmt::Display for NetworkViewReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "network {} (network id {})",
            self.network, self.network_id
        )?;
        writeln!(f, "native asset {}", self.native_asset)?;
        if !self
            .endpoints
            .iter()
            .any(|endpoint| endpoint.service == "rpc")
        {
            writeln!(
                f,
                "no active RPC config; add one with `edw network rpc add <name> --url <url>`"
            )?;
        }
        for (index, endpoint) in self.endpoints.iter().enumerate() {
            let line = endpoint_line(endpoint);
            if index + 1 == self.endpoints.len() {
                write!(f, "{line}")?;
            } else {
                writeln!(f, "{line}")?;
            }
        }
        Ok(())
    }
}

impl NetworkViewArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let network = instance.network();
        let active = instance.active_rpc().await?;
        let latest_block = if self.status {
            let endpoint = active
                .as_ref()
                .ok_or(InstanceError::NoRpcConfigs)?
                .connect()?;
            Some(checked_block_height(endpoint.as_ref(), network.id).await?)
        } else {
            None
        };
        let mut endpoints = Vec::new();
        if let Some(config) = active {
            let url = match config.kind {
                RpcConfigKind::Http { url } => url,
            };
            endpoints.push(EndpointLine {
                service: "rpc".to_string(),
                name: Some(config.name),
                url: Some(url),
                active: true,
                block_range: Some(config.event_block_range.get()),
                interval_ms: Some(config.call_interval_ms),
            });
        }
        let bundlers = instance.bundler_urls().await?;
        if bundlers.is_empty() {
            endpoints.push(EndpointLine {
                service: "bundler".to_string(),
                name: None,
                url: None,
                active: false,
                block_range: None,
                interval_ms: None,
            });
        } else {
            for url in bundlers {
                endpoints.push(EndpointLine {
                    service: "bundler".to_string(),
                    name: None,
                    url: Some(url.to_string()),
                    active: true,
                    block_range: None,
                    interval_ms: None,
                });
            }
        }
        let indexer = instance.indexer_config().await?;
        let indexer_active = indexer.enabled && indexer.url.is_some();
        endpoints.push(EndpointLine {
            service: "indexer".to_string(),
            name: None,
            url: indexer.url,
            active: indexer_active,
            block_range: None,
            interval_ms: None,
        });
        let view = NetworkViewReport {
            network: network.id.to_string(),
            network_id: network.id.0,
            native_asset: network.native_asset.clone(),
            endpoints,
        };
        match latest_block {
            Some(latest_block) => NetworkStatusReport {
                view,
                chain_id: network.id.0,
                latest_block,
            }
            .emit(global.mode()),
            None => view.emit(global.mode()),
        }
    }
}

async fn checked_block_height(
    endpoint: &dyn NetworkEndpoint,
    network_id: NetworkId,
) -> Result<u64, NetworkEndpointError> {
    endpoint.verify_network_id(network_id).await?;
    endpoint.block_height().await
}

fn endpoint_line(endpoint: &EndpointLine) -> String {
    let state = if endpoint.active {
        "active"
    } else {
        "inactive"
    };
    match endpoint.service.as_str() {
        "rpc" => format!(
            "rpc {} {} blockrange {} interval {} {state}",
            endpoint.name.as_deref().unwrap_or(""),
            endpoint.url.as_deref().unwrap_or(""),
            endpoint.block_range.unwrap_or(0),
            interval_label(endpoint.interval_ms.unwrap_or(0))
        ),
        "indexer" => match &endpoint.url {
            Some(url) => format!("indexer {url} {state}"),
            None => format!("indexer {state}"),
        },
        "bundler" => match &endpoint.url {
            Some(url) => format!("bundler {url} {state}"),
            None => format!("bundler {state}"),
        },
        other => format!("{other} {state}"),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use alloy_primitives::U64;
    use alloy_provider::{Provider, ProviderBuilder, mock::Asserter};
    use clap::Parser;
    use edw_core::network::SimpleNetworkEndpoint;

    use super::*;
    use crate::report::Mode;

    fn mock_endpoint(asserter: Asserter) -> SimpleNetworkEndpoint {
        SimpleNetworkEndpoint::new(
            ProviderBuilder::new()
                .connect_mocked_client(asserter)
                .erased(),
        )
    }

    #[test]
    fn status_is_an_opt_in_view_flag() {
        for (args, expected) in [
            (vec!["edw", "network", "view"], false),
            (vec!["edw", "network", "view", "--status"], true),
        ] {
            let cli = crate::Cli::try_parse_from(args).unwrap();
            assert!(matches!(
                cli.command,
                crate::Command::Network(crate::network::Command::View(NetworkViewArgs { status }))
                    if status == expected
            ));
        }
    }

    #[tokio::test]
    async fn checks_the_chain_then_reads_the_height() {
        let asserter = Asserter::new();
        asserter.push_success(&U64::from(31_337));
        asserter.push_success(&U64::from(0));
        assert_eq!(
            checked_block_height(&mock_endpoint(asserter), NetworkId(31_337))
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn rejects_the_wrong_chain_before_reading_the_height() {
        let asserter = Asserter::new();
        asserter.push_success(&U64::from(1));
        assert!(matches!(
            checked_block_height(&mock_endpoint(asserter), NetworkId(31_337)).await,
            Err(NetworkEndpointError::NetworkMismatch {
                expected: 31_337,
                found: 1
            })
        ));
    }

    #[tokio::test]
    async fn reports_a_failed_height_request_as_an_error() {
        let asserter = Asserter::new();
        asserter.push_success(&U64::from(31_337));
        asserter.push_failure_msg("height unavailable");
        let error = checked_block_height(&mock_endpoint(asserter), NetworkId(31_337))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("height unavailable"));
    }

    #[test]
    fn keeps_the_offline_json_and_gives_status_its_own_kind() {
        let view = NetworkViewReport {
            network: "local".to_string(),
            network_id: 31_337,
            native_asset: "eth".to_string(),
            endpoints: Vec::new(),
        };
        assert_eq!(
            view.format(Mode::Json).unwrap(),
            r#"{"kind":"edw/network-view","version":3,"network":"local","network_id":31337,"native_asset":"eth","endpoints":[]}"#,
        );
        let report = NetworkStatusReport {
            view,
            chain_id: 31_337,
            latest_block: 0,
        };
        assert_eq!(
            report.format(Mode::Json).unwrap(),
            r#"{"kind":"edw/network-status","version":1,"network":"local","network_id":31337,"native_asset":"eth","endpoints":[],"chain_id":31337,"latest_block":0}"#,
        );
        assert!(
            report
                .to_string()
                .ends_with("RPC chain id 31337\nlatest block 0")
        );
    }
}
