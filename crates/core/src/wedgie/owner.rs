use std::time::Duration;

use alloy_primitives::{Address, Bytes, U256, hex};
use alloy_sol_types::SolValue;
use serde_json::{Value, json};

use super::{
    WedgieKeys,
    device::{WedgieDevice, WedgieError, parse_hex, parse_pq, parse_word},
    slh_hash,
};
use crate::safe::{OwnerSignature, SafeOwner, SafeOwnerError, SafeTx};

const LEAN_SPHINCS_SIGNATURE_LEN: usize = 5_646;
/// Longer data goes ahead in `pq_data` pieces, which keep each line short for the device.
const INLINE_DATA: usize = 200;
const DATA_PIECE: usize = 250;
const DATA_TIMEOUT: Duration = Duration::from_secs(10);
/// Two minutes for the holder to press, then about 40 seconds of signing, or two minutes more
/// when the device must rebuild its key's top tree.
const SIGN_TIMEOUT: Duration = Duration::from_mins(5);

/// A wedgie's `BothSigner` as a Safe owner: each approval needs a press on the device.
pub struct WedgieOwner {
    device: WedgieDevice,
    keys: WedgieKeys,
}

impl WedgieOwner {
    /// Wraps `device` as the owner for `keys`.
    ///
    /// # Errors
    /// [`SafeOwnerError::WrongDevice`] if the device holds other keys.
    pub fn new(device: WedgieDevice, keys: WedgieKeys) -> Result<Self, SafeOwnerError> {
        if device.keys().map_err(other)? != keys {
            return Err(SafeOwnerError::WrongDevice);
        }
        Ok(Self { device, keys })
    }

    /// How many signatures the device's post-quantum key has made.
    #[must_use]
    pub fn count(&self) -> Option<u64> {
        self.device.hello().pq_count
    }

    async fn send_data(&self, data: &Bytes) -> Result<(), WedgieError> {
        for (index, piece) in data.chunks(DATA_PIECE).enumerate() {
            let at = index * DATA_PIECE;
            let answer = self
                .device
                .request(
                    json!({"type": "pq_data", "at": at, "hex": hex::encode(piece)}),
                    DATA_TIMEOUT,
                )
                .await?;
            if answer.message["have"].as_u64() != Some((at + piece.len()) as u64) {
                return Err(WedgieError::Protocol("data piece not taken".into()));
            }
        }
        Ok(())
    }

    fn check_key(&self, answer: &Value) -> Result<(), SafeOwnerError> {
        let pk = answer["pk"].as_str().ok_or_else(|| other(protocol("pk")))?;
        if parse_pq(pk).map_err(other)? != self.keys.pq {
            return Err(SafeOwnerError::WrongDevice);
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl SafeOwner for WedgieOwner {
    fn owner(&self) -> Address {
        self.keys.owner()
    }

    async fn sign_safe_tx(
        &self,
        tx: &SafeTx,
        safe: Address,
        chain_id: u64,
    ) -> Result<OwnerSignature, SafeOwnerError> {
        let key = self
            .device
            .request(json!({"type": "pq_key"}), Duration::from_secs(5))
            .await
            .map_err(from_device)?;
        self.check_key(&key.message)?;

        let data = if tx.data.len() > INLINE_DATA {
            self.send_data(&tx.data).await.map_err(from_device)?;
            "@".to_owned()
        } else {
            tx.data.to_string()
        };
        let zero = Address::ZERO.to_string();
        let request = json!({
            "type": "pq_sign",
            "tx": {
                "both": true,
                "chainId": chain_id,
                "safe": safe.to_string(),
                "to": tx.to.to_string(),
                "value": tx.value.to_string(),
                "data": data,
                "operation": tx.operation as u8,
                "safeTxGas": "0",
                "baseGas": "0",
                "gasPrice": "0",
                "gasToken": zero,
                "refundReceiver": zero,
                "nonce": tx.nonce.to_string(),
            },
        });
        let answer = self
            .device
            .request(request, SIGN_TIMEOUT)
            .await
            .map_err(from_device)?;
        let signed = &answer.message;
        if signed["type"] != "pq_sig" {
            return Err(other(protocol("answer type")));
        }
        self.check_key(signed)?;

        let hash = tx.hash(safe, chain_id);
        if parse_word(signed, "safeTxHash").map_err(other)? != hash {
            return Err(other(protocol("safeTxHash differs from the transaction's")));
        }
        if parse_word(signed, "slhHash").map_err(other)? != slh_hash(chain_id, self.owner(), hash) {
            return Err(other(protocol("slhHash differs from this owner's")));
        }
        if answer.signature.len() != LEAN_SPHINCS_SIGNATURE_LEN {
            return Err(other(protocol("signature length")));
        }

        let curve = &signed["curve"];
        let client_data_fields = curve["clientDataFields"]
            .as_str()
            .ok_or_else(|| other(protocol("clientDataFields")))?;
        let curve_signature = (
            parse_hex(curve, "authenticatorData").map_err(other)?,
            Bytes::copy_from_slice(client_data_fields.as_bytes()),
            U256::from_be_bytes(parse_word(curve, "r").map_err(other)?.0),
            U256::from_be_bytes(parse_word(curve, "s").map_err(other)?.0),
        )
            .abi_encode_params();
        let signature =
            (Bytes::from(curve_signature), Bytes::from(answer.signature)).abi_encode_params();
        Ok(OwnerSignature::Contract(signature.into()))
    }
}

fn protocol(what: &str) -> WedgieError {
    WedgieError::Protocol(what.to_owned())
}

fn other(error: WedgieError) -> SafeOwnerError {
    SafeOwnerError::Other(Box::new(error))
}

fn from_device(error: WedgieError) -> SafeOwnerError {
    match error {
        WedgieError::Refused => SafeOwnerError::Rejected,
        WedgieError::Timeout(_) => SafeOwnerError::Timeout,
        error => other(error),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        fmt::Write as _,
        io::{Read, Write},
        sync::{Arc, Mutex},
    };

    use alloy_primitives::{B256, b256, fixed_bytes};

    use super::*;
    use crate::{safe::Operation, wedgie::P256Point};

    const SAFE: Address = Address::repeat_byte(0x5a);
    const CHAIN_ID: u64 = 8453;
    const R: B256 = b256!("0x1111111111111111111111111111111111111111111111111111111111111111");
    const S: B256 = b256!("0x2222222222222222222222222222222222222222222222222222222222222222");
    const FIELDS: &str = r#""origin":"https://wedgie.dev""#;

    type Respond = Box<dyn FnMut(&Value) -> String + Send>;

    /// A wedgie that answers each request line with what `respond` writes.
    struct FakePort {
        written: Vec<u8>,
        output: VecDeque<u8>,
        respond: Respond,
        seen: Arc<Mutex<Vec<Value>>>,
    }

    impl Write for FakePort {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.written.extend_from_slice(bytes);
            while let Some(end) = self.written.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.written.drain(..=end).collect();
                let request: Value = serde_json::from_slice(&line).expect("request is JSON");
                self.output.extend((self.respond)(&request).bytes());
                self.seen.lock().unwrap().push(request);
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Read for FakePort {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let read = self.output.len().min(buffer.len());
            for (slot, byte) in buffer.iter_mut().zip(self.output.drain(..read)) {
                *slot = byte;
            }
            Ok(read)
        }
    }

    fn keys() -> WedgieKeys {
        WedgieKeys {
            pq: fixed_bytes!(
                "0x00112233445566778899aabbccddeeff102132435465768798a9bacbdcedfe0f0a1b2c3d"
            ),
            curve: P256Point {
                x: b256!("0x7268876e19db7d7a651d55d5f3cd08b0f14f0f2d99ac383d56e705cc58b2de09"),
                y: b256!("0x272f3460d10844d9d8a77c0f6f5754c8e1c7fa3a58c6671f9199d8710af43878"),
            },
        }
    }

    fn tx(data: Bytes) -> SafeTx {
        SafeTx {
            to: Address::repeat_byte(0x41),
            value: U256::from(1_000),
            data,
            operation: Operation::Call,
            nonce: U256::from(3),
        }
    }

    fn line(value: &Value) -> String {
        format!("{value}\n")
    }

    /// Answers `hello` and `pq_key` with `pk`, and everything else with `rest`.
    fn device(
        pk: &str,
        mut rest: impl FnMut(&Value) -> String + Send + 'static,
    ) -> (WedgieOwner, Arc<Mutex<Vec<Value>>>) {
        let curve = keys().curve;
        let pk = pk.to_owned();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let port = FakePort {
            written: Vec::new(),
            output: VecDeque::new(),
            seen: seen.clone(),
            respond: Box::new(move |request| {
                let id = request["id"].clone();
                match request["type"].as_str() {
                    Some("hello") => line(&json!({
                        "id": id, "type": "hello", "app": "pqsafe-21", "pq": pk,
                        "pq_scheme": "leansphincs", "pq_count": 7, "pq_curve": curve,
                    })),
                    Some("pq_key") => line(&json!({"id": id, "type": "pq_key", "pk": pk})),
                    _ => rest(request),
                }
            }),
        };
        let device = WedgieDevice::from_port(Box::new(port)).expect("hello");
        let owner = WedgieOwner {
            device,
            keys: keys(),
        };
        (owner, seen)
    }

    fn pk() -> String {
        hex::encode(keys().pq)
    }

    /// Signs like PQ Safe Signer: a log line, the signature in 256-byte pieces, then `pq_sig`,
    /// with the chip's signature only when `tx.both` asks for it.
    fn signs(signature: Vec<u8>, safe_tx_hash: B256) -> impl FnMut(&Value) -> String + Send {
        move |request| {
            if request["type"] == "pq_data" {
                let have = request["at"].as_u64().unwrap()
                    + request["hex"].as_str().unwrap().len() as u64 / 2;
                return line(&json!({"id": request["id"], "type": "pq_data", "have": have}));
            }
            let mut out = String::from("pqsafe: signing\n");
            for piece in signature.chunks(256) {
                writeln!(out, "@sig \"{}\"", hex::encode(piece)).expect("writes to a String");
            }
            let mut answer = json!({
                "id": request["id"], "type": "pq_sig", "safeTxHash": safe_tx_hash,
                "pk": hex::encode(keys().pq), "bytes": 5646, "count": 8,
            });
            if request["tx"]["both"] == true {
                answer["curve"] = json!({"r": R, "s": S, "authenticatorData": "0xa1a2", "clientDataFields": FIELDS});
                answer["slhHash"] = json!(slh_hash(CHAIN_ID, keys().owner(), safe_tx_hash));
            }
            out + &line(&answer)
        }
    }

    /// `abi.encode(bytes, bytes)` of the `WebAuthn` signature and the leanSPHINCS one, laid out
    /// word by word as `BothSigner` and Safe's passkey signer decode them.
    fn expected_signature(pq_signature: &[u8]) -> Vec<u8> {
        let word = |value: usize| U256::from(value).to_be_bytes::<32>().to_vec();
        let padded = |bytes: &[u8]| {
            let mut out = bytes.to_vec();
            out.resize(bytes.len().div_ceil(32) * 32, 0);
            out
        };
        let curve = [
            word(128),
            word(128 + 64),
            R.to_vec(),
            S.to_vec(),
            word(2),
            padded(&[0xa1, 0xa2]),
            word(FIELDS.len()),
            padded(FIELDS.as_bytes()),
        ]
        .concat();
        [
            word(64),
            word(64 + 32 + curve.len()),
            word(curve.len()),
            curve,
            word(pq_signature.len()),
            padded(pq_signature),
        ]
        .concat()
    }

    #[tokio::test]
    async fn a_press_gives_both_signatures_as_the_owner_contract_reads_them() {
        let tx = tx(Bytes::new());
        let pq_signature = vec![0xab; LEAN_SPHINCS_SIGNATURE_LEN];
        let (owner, _) = device(&pk(), signs(pq_signature.clone(), tx.hash(SAFE, CHAIN_ID)));

        let signature = owner.sign_safe_tx(&tx, SAFE, CHAIN_ID).await.unwrap();

        assert_eq!(
            signature,
            OwnerSignature::Contract(expected_signature(&pq_signature).into())
        );
    }

    #[tokio::test]
    async fn long_data_goes_ahead_in_pieces() {
        let tx = tx(Bytes::from(vec![0x7f; 600]));
        let (owner, seen) = device(
            &pk(),
            signs(vec![0; LEAN_SPHINCS_SIGNATURE_LEN], tx.hash(SAFE, CHAIN_ID)),
        );

        owner.sign_safe_tx(&tx, SAFE, CHAIN_ID).await.unwrap();

        let seen = seen.lock().unwrap();
        let pieces: Vec<u64> = seen
            .iter()
            .filter(|request| request["type"] == "pq_data")
            .map(|request| request["at"].as_u64().unwrap())
            .collect();
        assert_eq!(pieces, [0, 250, 500]);
        assert_eq!(seen.last().unwrap()["tx"]["data"], "@");
    }

    #[tokio::test]
    async fn a_red_press_is_a_rejection() {
        let (owner, _) = device(&pk(), |request| {
            line(&json!({"id": request["id"], "type": "refused"}))
        });

        let result = owner.sign_safe_tx(&tx(Bytes::new()), SAFE, CHAIN_ID).await;

        assert!(matches!(result, Err(SafeOwnerError::Rejected)));
    }

    #[tokio::test]
    async fn another_key_on_the_device_is_the_wrong_device() {
        let other = "ff".repeat(36);
        let (owner, seen) = device(&other, |_| String::new());

        let result = owner.sign_safe_tx(&tx(Bytes::new()), SAFE, CHAIN_ID).await;

        assert!(matches!(result, Err(SafeOwnerError::WrongDevice)));
        assert!(
            seen.lock()
                .unwrap()
                .iter()
                .all(|request| request["type"] != "pq_sign")
        );
    }

    #[tokio::test]
    async fn a_signature_for_another_transaction_is_refused() {
        let (owner, _) = device(
            &pk(),
            signs(vec![0; LEAN_SPHINCS_SIGNATURE_LEN], B256::ZERO),
        );

        let result = owner.sign_safe_tx(&tx(Bytes::new()), SAFE, CHAIN_ID).await;

        assert!(matches!(
            result,
            Err(SafeOwnerError::Other(error))
                if error.to_string().contains("safeTxHash differs")
        ));
    }
}
