use super::NetworkId;

const PIMLICO_RPC: &str = "https://public.pimlico.io/v2";

/// The bundler URLs a new wallet on `network_id` starts with, in fallback order.
///
/// Mainnet and Sepolia start on the public Pimlico endpoint. Any other network starts with
/// none, until one is added.
#[must_use]
pub fn default_bundler_urls(network_id: NetworkId) -> Vec<String> {
    match network_id.0 {
        1 | 11_155_111 => vec![format!("{PIMLICO_RPC}/{}/rpc", network_id.0)],
        _ => Vec::new(),
    }
}
