# edw-executor

Common trait for Ethereum executors.

Executors are generic entities capable of sending Ethereum calls. They provide an abstraction over different `SmartAccount` implementations.

# Examples

```rust,no_run
use std::time::Duration;

use edw_executor::Executor;
use edw_primitives::Call;
use alloy_primitives::{Address, Bytes, U256};

# async fn example(executor: impl Executor) -> Result<(), Box<dyn std::error::Error>> {
let call = Call::new(Address::repeat_byte(0xaa), Bytes::new(), U256::ZERO);
let prepared = executor.prepare(&[call]).await?;
let call_id = executor.execute(prepared).await?;

let receipt = executor.await_call(call_id, Duration::from_secs(30)).await?;

# Ok(())
# }

```