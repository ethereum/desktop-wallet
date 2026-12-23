# edw-signer-protocol

The messages the wallet and an external signer exchange: JSON-RPC 2.0 requests and responses, each with a protocol version. Bytes in, bytes out; the transport is up to the caller. Example messages are in `tests/vectors`. A signer shows the user what it signs, refuses chain ids it does not know, and answers every request it can read, including one it refuses.

## Example

```rust
use alloy_consensus::{SignableTransaction, TxEip1559};
use alloy_primitives::Address;
use edw_signer_protocol::{EcdsaSignature, ErrorObject, Method, Request, Response};

# fn main() -> Result<(), edw_signer_protocol::ProtocolError> {
let request = Request {
    id: 1,
    method: Method::SignTransaction {
        address: Address::repeat_byte(0xaa),
        transaction: TxEip1559::default().encoded_for_signing().into(),
    },
};
let bytes = request.encode();

// On the signer.
let received = Request::decode(&bytes)?;
let reply: Response<EcdsaSignature> = Response {
    id: received.id,
    outcome: Err(ErrorObject::new(ErrorObject::USER_REJECTED, "declined")),
};
let reply = Response::<EcdsaSignature>::decode(&reply.encode()?)?;
assert_eq!(reply.id, 1);
# Ok(())
# }
```
