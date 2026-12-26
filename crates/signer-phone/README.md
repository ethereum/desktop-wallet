# edw-signer-phone

An `EcdsaSigner` whose keys are on a phone. It writes `edw-signer-protocol` requests and checks the replies; a `Transport` from the caller carries the bytes both ways.

## Example

```rust,no_run
use std::sync::Arc;

use edw_signer_phone::{PhoneError, PhoneSigner, Transport, pair};

# async fn example(transport: Arc<dyn Transport>) -> Result<(), PhoneError> {
let pairing = pair(&[0], transport.as_ref()).await?;
let signer = PhoneSigner::new(pairing.seed_identity(), transport);
# Ok(())
# }
```
