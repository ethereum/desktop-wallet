use std::{fmt, num::NonZeroU64, time::Duration};

use clap::{Args, Subcommand, builder::NonEmptyStringValueParser};
use edw_network::{DEFAULT_EVENT_BLOCK_RANGE, RpcConfig, RpcConfigKind};
use serde::Serialize;

use crate::{GlobalArgs, failure, report::Report};

#[derive(Subcommand, Debug)]
pub enum Command {
    /// List this network's RPC configs. The active one is marked `*`.
    List(RpcConfigListArgs),
    /// Add an RPC config. It becomes active when none is, or when `--use` is set.
    Add(RpcConfigAddArgs),
    /// Make an RPC config the active one.
    Use(RpcConfigUseArgs),
}

#[derive(Args, Debug)]
pub struct RpcConfigListArgs {}

#[derive(Args, Debug)]
pub struct RpcConfigAddArgs {
    /// A name to select this RPC config by.
    #[arg(value_parser = NonEmptyStringValueParser::new())]
    name: String,
    /// http or https JSON-RPC URL.
    #[arg(long)]
    url: String,
    /// How many blocks one `eth_getLogs` request may cover.
    #[arg(long, hide_short_help = true, default_value_t = DEFAULT_EVENT_BLOCK_RANGE)]
    blockrange: NonZeroU64,
    /// How long to wait after one call to this RPC before the next. `0ms` waits nothing.
    #[arg(long, hide_short_help = true, default_value = "0ms", value_parser = parse_interval)]
    interval: Duration,
    /// Make this the active RPC config.
    #[arg(long)]
    r#use: bool,
}

#[derive(Args, Debug)]
pub struct RpcConfigUseArgs {
    /// The RPC config's name, as `list` shows it.
    name: String,
}

#[derive(Serialize)]
struct RpcConfigSummary {
    name: String,
    kind: &'static str,
    url: String,
    block_range: u64,
    interval_ms: u64,
    active: bool,
}

#[derive(Serialize)]
struct RpcConfigListReport {
    rpc_configs: Vec<RpcConfigSummary>,
}

#[derive(Serialize)]
struct RpcConfigAddReport {
    rpc_config: RpcConfigSummary,
}

#[derive(Serialize)]
struct RpcConfigUseReport {
    name: String,
}

impl RpcConfigSummary {
    fn new(config: RpcConfig, active: bool) -> Self {
        let (kind, url) = match config.kind {
            RpcConfigKind::Http { url } => ("http", url),
        };
        Self {
            name: config.name,
            kind,
            url,
            block_range: config.event_block_range.get(),
            interval_ms: config.call_interval_ms,
            active,
        }
    }
}

impl fmt::Display for RpcConfigSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {} {} blockrange {} interval {}",
            self.name,
            self.kind,
            self.url,
            self.block_range,
            interval_label(self.interval_ms)
        )
    }
}

impl Report for RpcConfigListReport {
    const KIND: &'static str = "edw/network-rpc-list";
    const VERSION: u32 = 2;
}

impl fmt::Display for RpcConfigListReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.rpc_configs.is_empty() {
            return write!(
                f,
                "No RPC configs. Add one with `edw network rpc add <name> --url <url>`."
            );
        }
        let lines: Vec<String> = self
            .rpc_configs
            .iter()
            .map(|config| {
                let mark = if config.active { "*" } else { " " };
                format!("{mark} {config}")
            })
            .collect();
        write!(f, "{}", lines.join("\n"))
    }
}

impl Report for RpcConfigAddReport {
    const KIND: &'static str = "edw/network-rpc-add";
    const VERSION: u32 = 2;
}

impl fmt::Display for RpcConfigAddReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "added RPC config {}", self.rpc_config)
    }
}

impl Report for RpcConfigUseReport {
    const KIND: &'static str = "edw/network-rpc-use";
    const VERSION: u32 = 1;
}

impl fmt::Display for RpcConfigUseReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "active RPC config {}", self.name)
    }
}

impl Command {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        match self {
            Self::List(args) => args.run(global).await,
            Self::Add(args) => args.run(global).await,
            Self::Use(args) => args.run(global).await,
        }
    }
}

impl RpcConfigListArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let instance = global.open().await?;
        let active = instance.active_rpc_config().await?.map(|(id, _)| id);
        let rpc_configs = instance
            .rpc_configs()
            .await?
            .into_iter()
            .map(|(id, config)| {
                let active = active == Some(id);
                RpcConfigSummary::new(config, active)
            })
            .collect();
        RpcConfigListReport { rpc_configs }.emit(global.mode())
    }
}

impl RpcConfigAddArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let mut instance = global.open().await?;
        let config = RpcConfig::with_call_interval(
            self.name.clone(),
            &self.url,
            self.blockrange,
            self.interval,
        )?;
        let configs = instance.rpc_configs().await?;
        if configs.values().any(|existing| existing.name == self.name) {
            return Err(failure::usage(format!(
                "RPC config `{}` already exists",
                self.name
            )));
        }
        let id = instance.add_rpc_config(config.clone()).await?;
        if self.r#use {
            instance.activate_rpc_config(id).await?;
        }
        let active = instance.active_rpc_config().await?;
        let active = active.is_some_and(|(active, _)| active == id);
        RpcConfigAddReport {
            rpc_config: RpcConfigSummary::new(config, active),
        }
        .emit(global.mode())
    }
}

impl RpcConfigUseArgs {
    pub async fn run(&self, global: &GlobalArgs) -> Result<(), anyhow::Error> {
        let mut instance = global.open().await?;
        let configs = instance.rpc_configs().await?;
        let (id, _) = configs
            .iter()
            .find(|(_, config)| config.name == self.name)
            .ok_or_else(|| failure::usage(format!("no RPC config `{}`", self.name)))?;

        instance.activate_rpc_config(*id).await?;
        RpcConfigUseReport {
            name: self.name.clone(),
        }
        .emit(global.mode())
    }
}

fn parse_interval(raw: &str) -> Result<Duration, String> {
    let raw = raw.trim();
    if let Some(millis) = raw.strip_suffix("ms") {
        let millis = millis
            .trim()
            .parse::<u64>()
            .map_err(|_| format!("invalid interval `{raw}`"))?;
        return Ok(Duration::from_millis(millis));
    }
    if let Some(seconds) = raw.strip_suffix('s') {
        let seconds = seconds
            .trim()
            .parse::<u64>()
            .map_err(|_| format!("invalid interval `{raw}`"))?;
        return Ok(Duration::from_secs(seconds));
    }
    Err(format!(
        "invalid interval `{raw}`; use a duration such as 0ms, 500ms, or 1s"
    ))
}

pub fn interval_label(millis: u64) -> String {
    if millis > 0 && millis.is_multiple_of(1000) {
        format!("{}s", millis / 1000)
    } else {
        format!("{millis}ms")
    }
}
