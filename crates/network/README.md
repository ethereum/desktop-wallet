# edw-network

Network identity and chain access for the EDW desktop wallet.

## Example

```rust,no_run
use edw_network::{DEFAULT_EVENT_BLOCK_RANGE, NetworkEndpointError, RpcConfig};
use edw_primitives::NetworkId;

# async fn example() -> Result<(), NetworkEndpointError> {
let config = RpcConfig::http(
    "local".to_string(),
    "http://127.0.0.1:8545",
    DEFAULT_EVENT_BLOCK_RANGE,
)?;

let endpoint = config.connect()?;
endpoint.verify_network_id(NetworkId(31_337)).await?;
let height = endpoint.block_height().await?;
# Ok(())
# }
```
