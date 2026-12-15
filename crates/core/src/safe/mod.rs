//! Sending calls from a Safe (1.3.0 and 1.4.1) approved by one owner.

pub use account::{SafeAccount, SafeError, SignedSafeTx};
use alloy_dyn_abi::TypedData;
use alloy_primitives::{Address, B256, Bytes, U256, address};
use alloy_sol_types::{Eip712Domain, SolCall, SolStruct, eip712_domain};
pub use owner::{OwnerSignature, SafeOwner, SafeOwnerError, SignerOwner};

use crate::call::Call;

mod account;
mod owner;

mod sol {
    use alloy_sol_types::sol;

    sol!(
        #[derive(serde::Serialize)]
        struct SafeTx {
            address to;
            uint256 value;
            bytes data;
            uint8 operation;
            uint256 safeTxGas;
            uint256 baseGas;
            uint256 gasPrice;
            address gasToken;
            address refundReceiver;
            uint256 nonce;
        }

        contract Safe {
            function nonce() external view returns (uint256);
            function getThreshold() external view returns (uint256);
            function getOwners() external view returns (address[] memory);
            function execTransaction(
                address to,
                uint256 value,
                bytes calldata data,
                uint8 operation,
                uint256 safeTxGas,
                uint256 baseGas,
                uint256 gasPrice,
                address gasToken,
                address refundReceiver,
                bytes memory signatures
            ) external payable returns (bool success);
        }

        contract MultiSend {
            function multiSend(bytes memory transactions) external payable;
        }
    );
}

/// `MultiSendCallOnly` 1.4.1, the same address on every chain Safe supports.
pub const MULTI_SEND_CALL_ONLY: Address = address!("0x9641d764fc13c8b624c04430c7356c1c7c8102e2");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Operation {
    Call = 0,
    DelegateCall = 1,
}

/// One Safe transaction, with no gas refund: `safeTxGas`, `baseGas` and `gasPrice` are zero and
/// the gas token and refund receiver are the zero address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafeTx {
    pub to: Address,
    pub value: U256,
    pub data: Bytes,
    pub operation: Operation,
    pub nonce: U256,
}

impl SafeTx {
    /// The transaction that runs `calls` at `nonce`: one call directly, several through
    /// [`MULTI_SEND_CALL_ONLY`]. `None` when `calls` is empty.
    #[must_use]
    pub fn from_calls(calls: &[Call], nonce: U256) -> Option<Self> {
        Some(match calls {
            [] => return None,
            [call] => Self {
                to: call.target,
                value: call.value,
                data: call.data.clone(),
                operation: Operation::Call,
                nonce,
            },
            calls => Self {
                to: MULTI_SEND_CALL_ONLY,
                value: U256::ZERO,
                data: multi_send(calls),
                operation: Operation::DelegateCall,
                nonce,
            },
        })
    }

    /// The hash the Safe's owners approve (`getTransactionHash`).
    #[must_use]
    pub fn hash(&self, safe: Address, chain_id: u64) -> B256 {
        self.to_sol().eip712_signing_hash(&domain(safe, chain_id))
    }

    /// This transaction as EIP-712 typed data, for a signer that signs typed data.
    #[must_use]
    pub fn typed_data(&self, safe: Address, chain_id: u64) -> TypedData {
        TypedData::from_struct(&self.to_sol(), Some(domain(safe, chain_id)))
    }

    /// The `execTransaction` call that runs this transaction on `safe` with `signatures`.
    #[must_use]
    pub fn exec_call(&self, safe: Address, signatures: Bytes) -> Call {
        let data = sol::Safe::execTransactionCall {
            to: self.to,
            value: self.value,
            data: self.data.clone(),
            operation: self.operation as u8,
            safeTxGas: U256::ZERO,
            baseGas: U256::ZERO,
            gasPrice: U256::ZERO,
            gasToken: Address::ZERO,
            refundReceiver: Address::ZERO,
            signatures,
        }
        .abi_encode();
        Call::new(safe, data.into(), U256::ZERO)
    }

    fn to_sol(&self) -> sol::SafeTx {
        sol::SafeTx {
            to: self.to,
            value: self.value,
            data: self.data.clone(),
            operation: self.operation as u8,
            safeTxGas: U256::ZERO,
            baseGas: U256::ZERO,
            gasPrice: U256::ZERO,
            gasToken: Address::ZERO,
            refundReceiver: Address::ZERO,
            nonce: self.nonce,
        }
    }
}

// Safe's domain has no name or version.
fn domain(safe: Address, chain_id: u64) -> Eip712Domain {
    eip712_domain! {
        chain_id: chain_id,
        verifying_contract: safe,
    }
}

/// `multiSend` calldata for `calls`, every one a plain call (operation 0).
#[must_use]
pub fn multi_send(calls: &[Call]) -> Bytes {
    let mut packed = Vec::new();
    for call in calls {
        packed.push(Operation::Call as u8);
        packed.extend_from_slice(call.target.as_slice());
        packed.extend_from_slice(&call.value.to_be_bytes::<32>());
        packed.extend_from_slice(&U256::from(call.data.len()).to_be_bytes::<32>());
        packed.extend_from_slice(&call.data);
    }
    sol::MultiSend::multiSendCall {
        transactions: packed.into(),
    }
    .abi_encode()
    .into()
}

/// `execTransaction`'s `signatures` for one entry per owner, in the order Safe's
/// `checkNSignatures` requires: ascending owner address, contract data after the static parts.
#[must_use]
pub fn encode_signatures(mut entries: Vec<(Address, OwnerSignature)>) -> Bytes {
    entries.sort_by_key(|(owner, _)| *owner);
    let mut fixed = Vec::with_capacity(entries.len() * 65);
    let mut dynamic = Vec::new();
    let static_len = entries.len() * 65;
    for (owner, signature) in &entries {
        match signature {
            OwnerSignature::Ecdsa(signature) => fixed.extend_from_slice(&signature.as_bytes()),
            OwnerSignature::Contract(data) => {
                fixed.extend_from_slice(owner.into_word().as_slice());
                fixed
                    .extend_from_slice(&U256::from(static_len + dynamic.len()).to_be_bytes::<32>());
                fixed.push(0);
                dynamic.extend_from_slice(&U256::from(data.len()).to_be_bytes::<32>());
                dynamic.extend_from_slice(data);
            }
        }
    }
    fixed.extend_from_slice(&dynamic);
    fixed.into()
}

#[cfg(test)]
mod tests {
    use alloy_primitives::{Signature, hex};
    use serde::Deserialize;

    use super::*;

    /// Safe transactions executed on Base, read from their `SafeMultiSigTransaction` and
    /// `ExecutionSuccess` events.
    const BASE_VECTORS: &str = include_str!("base_vectors.json");

    #[derive(Deserialize)]
    struct Vector {
        chain_id: u64,
        safe: Address,
        to: Address,
        value: U256,
        data: Bytes,
        operation: u8,
        nonce: u64,
        signatures: Bytes,
        safe_tx_hash: B256,
    }

    fn vectors() -> Vec<Vector> {
        serde_json::from_str(BASE_VECTORS).expect("vector file")
    }

    fn safe_tx(vector: &Vector) -> SafeTx {
        SafeTx {
            to: vector.to,
            value: vector.value,
            data: vector.data.clone(),
            operation: if vector.operation == 1 {
                Operation::DelegateCall
            } else {
                Operation::Call
            },
            nonce: U256::from(vector.nonce),
        }
    }

    /// Splits `multiSend` calldata back into calls.
    fn unpack_multi_send(data: &[u8]) -> Vec<Call> {
        let packed = sol::MultiSend::multiSendCall::abi_decode(data)
            .expect("multiSend calldata")
            .transactions;
        let mut calls = Vec::new();
        let mut at = 0;
        while at < packed.len() {
            assert_eq!(packed[at], 0, "MultiSendCallOnly runs plain calls only");
            let target = Address::from_slice(&packed[at + 1..at + 21]);
            let value = U256::from_be_slice(&packed[at + 21..at + 53]);
            let len = U256::from_be_slice(&packed[at + 53..at + 85]).to::<usize>();
            let data = Bytes::copy_from_slice(&packed[at + 85..at + 85 + len]);
            calls.push(Call::new(target, data, value));
            at += 85 + len;
        }
        calls
    }

    #[test]
    fn hash_matches_executed_safe_transactions() {
        for vector in vectors() {
            assert_eq!(
                safe_tx(&vector).hash(vector.safe, vector.chain_id),
                vector.safe_tx_hash
            );
        }
    }

    #[test]
    fn typed_data_signs_the_same_hash() {
        for vector in vectors() {
            let typed = safe_tx(&vector).typed_data(vector.safe, vector.chain_id);
            assert_eq!(
                typed.eip712_signing_hash().expect("typed data hash"),
                vector.safe_tx_hash
            );
        }
    }

    #[test]
    fn several_calls_go_through_multi_send_call_only_as_executed() {
        let vector = vectors()
            .into_iter()
            .find(|vector| vector.to == MULTI_SEND_CALL_ONLY)
            .expect("a MultiSendCallOnly vector");
        let calls = unpack_multi_send(&vector.data);
        assert!(calls.len() > 1);

        assert_eq!(
            SafeTx::from_calls(&calls, U256::from(vector.nonce)),
            Some(safe_tx(&vector))
        );
    }

    #[test]
    fn one_call_is_sent_directly() {
        let call = Call::new(
            Address::repeat_byte(7),
            Bytes::from_static(b"\x01"),
            U256::from(3),
        );
        let tx = SafeTx::from_calls(std::slice::from_ref(&call), U256::ZERO).expect("one call");
        assert_eq!(
            (tx.to, tx.value, tx.data, tx.operation),
            (call.target, call.value, call.data, Operation::Call)
        );
    }

    #[test]
    fn ecdsa_entries_are_the_signatures_the_safe_accepted() {
        // A `v` above 30 marks an `eth_sign` approval, which no owner here produces.
        let plain: Vec<_> = vectors()
            .into_iter()
            .filter(|vector| {
                vector
                    .signatures
                    .chunks(65)
                    .all(|raw| matches!(raw[64], 27 | 28))
            })
            .collect();
        assert!(!plain.is_empty());
        for vector in plain {
            let mut entries: Vec<_> = vector
                .signatures
                .chunks(65)
                .map(|raw| {
                    let signature = Signature::from_raw(raw).expect("signature");
                    let owner = signature
                        .recover_address_from_prehash(&vector.safe_tx_hash)
                        .expect("recoverable");
                    (owner, OwnerSignature::Ecdsa(signature))
                })
                .collect();
            entries.reverse();

            assert_eq!(encode_signatures(entries), vector.signatures);
        }
    }

    /// The layout of a contract signature in Safe's `checkNSignatures`: `r` is the owner, `s`
    /// the offset of its data from the start of `signatures`, `v` zero, then the data's length
    /// and bytes after every static part.
    #[test]
    fn contract_entries_follow_every_static_part_in_owner_order() {
        let low = Address::repeat_byte(0x11);
        let high = Address::repeat_byte(0x22);
        let ecdsa = Signature::from_raw(&[0xaa; 65]).expect("signature");
        let encoded = encode_signatures(vec![
            (
                high,
                OwnerSignature::Contract(Bytes::from_static(&[0xcd, 0xef])),
            ),
            (low, OwnerSignature::Ecdsa(ecdsa)),
        ]);

        let expected = [
            ecdsa.as_bytes().to_vec(),
            high.into_word().to_vec(),
            U256::from(130).to_be_bytes::<32>().to_vec(),
            vec![0],
            U256::from(2).to_be_bytes::<32>().to_vec(),
            hex!("cdef").to_vec(),
        ]
        .concat();
        assert_eq!(encoded.as_ref(), expected.as_slice());
    }
}
