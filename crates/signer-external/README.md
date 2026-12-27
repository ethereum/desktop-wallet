# edw-signer-external

An `EcdsaSigner` whose keys are outside the wallet, such as on a phone or an offline computer. It writes `edw-signer-protocol` requests and checks the replies; a `Transport` from the caller carries the bytes both ways. An `ExternalSignerSource` derives the addresses of a paired signer without asking it.

## Example

```rust,no_run
use std::sync::Arc;

use edw_signer_external::{ExternalSigner, ExternalSignerError, Transport, pair};

# async fn example(transport: Arc<dyn Transport>) -> Result<(), ExternalSignerError> {
let pairing = pair(&[0], transport.as_ref()).await?;
let signer = ExternalSigner::new(pairing.seed_identity(), transport);
# Ok(())
# }
```
