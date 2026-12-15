use alloy_primitives::{Address, B256, FixedBytes, U256, address, b256, hex, keccak256};
use serde::{Deserialize, Serialize};

/// Arachnid's deterministic deployer, which puts `LeanKey` and `BothSigner` at the same
/// address on every chain.
const DETERMINISTIC_DEPLOYER: Address = address!("0x4e59b44847b379578588920cA78FbF26c0B4956C");
/// ethereum/lean-sphincs's verifier, build 1, which PQ Safe Signer v21 owns Safes through.
const LEAN_SPHINCS_VERIFIER: Address = address!("0x141120F50842B1334d7237d300cc5Dd003eA28cD");
/// Safe's passkey signer factory and singleton (safe-modules passkey v0.2.1).
const WEBAUTHN_SIGNER_FACTORY: Address = address!("0x1d31F259eE307358a26dFb23EB365939E8641195");
const WEBAUTHN_SIGNER_SINGLETON: Address = address!("0x4E27b51350e6c2083EE19011120F50DAfEc5CA50");
/// The passkey signer verifies with the chain's P-256 precompile and no fallback contract.
const WEBAUTHN_VERIFIERS: U256 = U256::from_limbs([0, 0, 0x100_0000_0000, 0]);
/// `keccak256("wedgie-pq BothSigner v1")`.
const BOTH_DOMAIN: B256 =
    b256!("0x1cc5aff5f16cbaebd16e1a5896134bf4a78dd2f0b7c8a9b9560e9eeef201c686");

const LEAN_KEY_CODE: &str = include_str!("lean_key.hex");
const BOTH_SIGNER_CODE: &str = include_str!("both_signer.hex");
const WEBAUTHN_SIGNER_PROXY_CODE: &str = include_str!("webauthn_signer_proxy.hex");

/// A wedgie's two public keys, from which its Safe owner's address follows.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WedgieKeys {
    /// The leanSPHINCS public key: `P` then the root, 18 bytes each.
    pub pq: FixedBytes<36>,
    /// The secure chip's P-256 public key.
    pub curve: P256Point,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct P256Point {
    pub x: B256,
    pub y: B256,
}

impl WedgieKeys {
    /// The `BothSigner` that owns this wedgie's Safes: it needs both keys' signatures.
    #[must_use]
    pub fn owner(&self) -> Address {
        let args = [
            self.passkey_signer().into_word(),
            self.lean_key().into_word(),
        ];
        DETERMINISTIC_DEPLOYER.create2_from_code(B256::ZERO, with_args(BOTH_SIGNER_CODE, &args))
    }

    fn lean_key(&self) -> Address {
        let mut p = B256::ZERO;
        p[..18].copy_from_slice(&self.pq[..18]);
        let mut root = B256::ZERO;
        root[..18].copy_from_slice(&self.pq[18..]);
        let args = [p, root, LEAN_SPHINCS_VERIFIER.into_word()];
        DETERMINISTIC_DEPLOYER.create2_from_code(B256::ZERO, with_args(LEAN_KEY_CODE, &args))
    }

    fn passkey_signer(&self) -> Address {
        let args = [
            WEBAUTHN_SIGNER_SINGLETON.into_word(),
            self.curve.x,
            self.curve.y,
            WEBAUTHN_VERIFIERS.into(),
        ];
        WEBAUTHN_SIGNER_FACTORY
            .create2_from_code(B256::ZERO, with_args(WEBAUTHN_SIGNER_PROXY_CODE, &args))
    }
}

/// What the post-quantum key signs for `safe_tx_hash` when `owner` is a `BothSigner`.
#[must_use]
pub fn slh_hash(chain_id: u64, owner: Address, safe_tx_hash: B256) -> B256 {
    let mut preimage = Vec::with_capacity(128);
    preimage.extend_from_slice(BOTH_DOMAIN.as_slice());
    preimage.extend_from_slice(&U256::from(chain_id).to_be_bytes::<32>());
    preimage.extend_from_slice(owner.into_word().as_slice());
    preimage.extend_from_slice(safe_tx_hash.as_slice());
    keccak256(preimage)
}

#[expect(
    clippy::expect_used,
    reason = "the creation code is a checked-in hex constant"
)]
fn with_args(code: &str, args: &[B256]) -> Vec<u8> {
    let mut init = hex::decode(code.trim()).expect("creation code is hex");
    for arg in args {
        init.extend_from_slice(arg.as_slice());
    }
    init
}

#[cfg(test)]
mod tests {
    use alloy_primitives::fixed_bytes;

    use super::*;

    /// A test key and what wedgie-pq's `SphincsSafeFactory` answered for it on Base.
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

    #[test]
    fn owner_is_where_the_factory_put_it() {
        assert_eq!(
            keys().owner(),
            address!("0xb4Eb4Aa1545614948244c0c10C8B0b9c1dBb1BFC")
        );
    }

    #[test]
    fn slh_hash_matches_the_contract() {
        assert_eq!(
            slh_hash(
                8453,
                address!("0x4A7477A781d14cFA428254b1b58dD9903f490D22"),
                B256::left_padding_from(&[0x12, 0x34]),
            ),
            b256!("0xcbddc9407e48de75edff1b8003c263647a43a30b460df7b89fbfc87206114e28")
        );
    }
}
