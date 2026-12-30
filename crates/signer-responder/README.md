# edw-signer-responder

The external signer's side of `edw-signer-protocol`. Bytes in, bytes out; it stores nothing.

- It checks a request without the seed, so an app can show it to the user and unlock the seed only once the user approves.
- When pairing, the app also shows `seed_identity`, for the user to compare with the wallet's.
- When a call fails, the app sends `RequestError::reply` back, if there is one.

## Example

```rust
use edw_signer_responder::{PendingRequest, RequestError};

# fn unlock_seed() -> [u8; 64] { [1; 64] }
fn answer(request: &[u8], approved: bool) -> Result<Vec<u8>, RequestError> {
    let request = PendingRequest::decode(request)?;
    println!("{:?}", request.action());
    if approved {
        request.approve(&unlock_seed())
    } else {
        request.decline()
    }
}
```

`examples/signer.rs` answers a request at the terminal, to try `edw profile pair` without an external signer. Take a picture of each code with a phone and hold it up to the camera. Use a recovery phrase made for testing.
