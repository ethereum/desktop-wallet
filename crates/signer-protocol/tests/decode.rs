#![expect(clippy::unwrap_used, reason = "test helpers panic on a broken fixture")]

use std::str::FromStr;

use alloy_consensus::{SignableTransaction, TxEip1559, TxLegacy};
use alloy_eips::eip2718::Encodable2718;
use alloy_primitives::{Bytes, Signature};
use bip32::{DerivationPath, Prefix, XPrv};
use edw_signer_protocol::{EcdsaSignature, Pairing, ProtocolError, Request, Response};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const SEED_IDENTITY: &str = "0x9858effd232b4033e47d90003d41ec34ecaeda94";
const OTHER_ADDRESS: &str = "0x00000000000000000000000000000000000000aa";

fn derive(path: &str) -> XPrv {
    let seed = bip39::Mnemonic::parse(PHRASE).unwrap().to_seed("");
    XPrv::derive_from_path(seed, &DerivationPath::from_str(path).unwrap()).unwrap()
}

fn xpub_at(path: &str) -> String {
    derive(path).public_key().to_string(Prefix::XPUB)
}

fn request(id: u64, method: &str, params: &str) -> Vec<u8> {
    format!(r#"{{"jsonrpc":"2.0","version":1,"id":{id},"method":"{method}","params":{params}}}"#)
        .into_bytes()
}

fn assert_invalid_transaction(transaction: impl Into<Bytes>, reason: &str) {
    let transaction = transaction.into();
    let bytes = request(
        1,
        "edw_signTransaction",
        &format!(r#"["{SEED_IDENTITY}","{transaction}"]"#),
    );
    assert!(matches!(
        Request::decode(&bytes),
        Err(ProtocolError::InvalidParams { id: 1, source, .. }) if source.to_string().contains(reason)
    ));
}

fn assert_invalid_signature(signature: &[u8], reason: &str) {
    let signature = Bytes::copy_from_slice(signature);
    let bytes = format!(r#"{{"jsonrpc":"2.0","version":1,"id":1,"result":"{signature}"}}"#);
    assert!(matches!(
        Response::<EcdsaSignature>::decode(bytes.as_bytes()),
        Err(ProtocolError::Malformed(error)) if error.to_string().contains(reason)
    ));
}

fn assert_invalid_pairing(seed_identity: &str, index: u32, key: &str, reason: &str) {
    assert_invalid_profiles(
        seed_identity,
        &format!(r#"[{{"index":{index},"xpub":"{key}"}}]"#),
        reason,
    );
}

fn assert_invalid_profiles(seed_identity: &str, profiles: &str, reason: &str) {
    let bytes = format!(
        r#"{{"jsonrpc":"2.0","version":1,"id":1,"result":{{"seedIdentity":"{seed_identity}","profiles":{profiles}}}}}"#
    );
    assert!(matches!(
        Response::<Pairing>::decode(bytes.as_bytes()),
        Err(ProtocolError::Malformed(error)) if error.to_string().contains(reason)
    ));
}

#[test]
fn a_request_from_another_protocol_version_keeps_the_request_id() {
    let bytes =
        br#"{"jsonrpc":"2.0","version":2,"id":1,"method":"edw_pair","params":[{"profiles":[0]}]}"#;
    assert!(matches!(
        Request::decode(bytes),
        Err(ProtocolError::Version { id: 1, found: 2 })
    ));
}

#[test]
fn a_request_with_another_jsonrpc_version_keeps_the_request_id() {
    let bytes =
        br#"{"jsonrpc":"1.0","version":1,"id":1,"method":"edw_pair","params":[{"profiles":[0]}]}"#;
    assert!(matches!(
        Request::decode(bytes),
        Err(ProtocolError::JsonRpc { id: 1, found }) if found == "1.0"
    ));
}

#[test]
fn an_unknown_method_keeps_the_request_id() {
    let bytes = request(7, "eth_sign", &format!(r#"["{SEED_IDENTITY}","0x00"]"#));
    assert!(matches!(
        Request::decode(&bytes),
        Err(ProtocolError::UnknownMethod { id: 7, method }) if method == "eth_sign"
    ));
}

#[test]
fn a_request_may_omit_params() {
    let bytes = br#"{"jsonrpc":"2.0","version":1,"id":9,"method":"eth_foo"}"#;
    assert!(matches!(
        Request::decode(bytes),
        Err(ProtocolError::UnknownMethod { id: 9, .. })
    ));
}

#[test]
fn an_authorization_for_every_chain_is_refused() {
    let bytes = request(
        1,
        "edw_signAuthorization",
        &format!(
            r#"["{SEED_IDENTITY}",{{"address":"0xe6cae83bde06e4c305530e199d7217f42808555b","chainId":"0x0","nonce":"0x0"}}]"#
        ),
    );
    assert!(matches!(
        Request::decode(&bytes),
        Err(ProtocolError::InvalidParams { id: 1, source, .. }) if source.to_string().contains("chain id 0")
    ));
}

#[test]
fn a_transaction_with_trailing_bytes_is_refused() {
    let mut transaction = TxEip1559::default().encoded_for_signing();
    transaction.push(0);
    assert_invalid_transaction(transaction, "not in its signing form");
}

#[test]
fn a_signed_legacy_transaction_is_refused() {
    let transaction = TxLegacy {
        chain_id: Some(1),
        ..TxLegacy::default()
    };
    let signed = transaction.into_signed(Signature::test_signature());
    assert_invalid_transaction(signed.encoded_2718(), "not in its signing form");
}

#[test]
fn a_transaction_without_a_chain_id_is_refused() {
    assert_invalid_transaction(
        TxLegacy::default().encoded_for_signing(),
        "without a chain id",
    );
}

#[test]
fn a_signature_of_another_length_is_refused() {
    assert_invalid_signature(&[27; 64], "length");
}

#[test]
fn a_signature_with_another_v_is_refused() {
    let mut signature = [1; 65];
    signature[64] = 0;
    assert_invalid_signature(&signature, "must be 27 or 28");
}

#[test]
fn a_response_from_another_protocol_version_is_refused_before_its_result() {
    let bytes = br#"{"jsonrpc":"2.0","version":2,"id":1,"result":{"new":"shape"}}"#;
    assert!(matches!(
        Response::<Bytes>::decode(bytes),
        Err(ProtocolError::Version { id: 1, found: 2 })
    ));
}

#[test]
fn a_response_without_exactly_one_of_result_and_error_is_refused() {
    for members in [
        "",
        r#","result":"0x00","error":{"code":4001,"message":"declined"}"#,
    ] {
        let bytes = format!(r#"{{"jsonrpc":"2.0","version":1,"id":1{members}}}"#);
        assert!(matches!(
            Response::<Bytes>::decode(bytes.as_bytes()),
            Err(ProtocolError::Outcome)
        ));
    }
}

#[test]
fn a_pairing_key_for_another_profile_is_refused() {
    assert_invalid_pairing(
        SEED_IDENTITY,
        5,
        &xpub_at("m/44'/60'/0'"),
        "not at m/44'/60'/5'",
    );
}

#[test]
fn a_pairing_key_at_the_wrong_depth_is_refused() {
    assert_invalid_pairing(SEED_IDENTITY, 0, &xpub_at("m/0'"), "not at m/44'/60'/0'");
}

#[test]
fn a_pairing_key_at_a_path_that_is_not_hardened_is_refused() {
    assert_invalid_pairing(
        SEED_IDENTITY,
        0,
        &xpub_at("m/44'/60'/0"),
        "not at m/44'/60'/0'",
    );
}

#[test]
fn a_pairing_xprv_is_refused() {
    let xprv = derive("m/44'/60'/0'").to_string(Prefix::XPRV);
    assert_invalid_pairing(SEED_IDENTITY, 0, &xprv, "not an `xpub`");
}

#[test]
fn a_pairing_whose_profile_0_is_not_the_seed_identity_is_refused() {
    assert_invalid_pairing(
        OTHER_ADDRESS,
        0,
        &xpub_at("m/44'/60'/0'"),
        "not seed identity",
    );
}

#[test]
fn a_pairing_with_a_second_key_for_a_profile_is_refused() {
    let key = xpub_at("m/44'/60'/0'");
    assert_invalid_profiles(
        SEED_IDENTITY,
        &format!(r#"[{{"index":0,"xpub":"{key}"}},{{"index":0,"xpub":"{key}"}}]"#),
        "duplicate profile index 0",
    );
}

#[test]
fn a_response_from_another_protocol_version_is_refused_before_its_error() {
    let bytes = br#"{"jsonrpc":"2.0","version":2,"id":1,"error":{"code":"NEW"}}"#;
    assert!(matches!(
        Response::<Bytes>::decode(bytes),
        Err(ProtocolError::Version { id: 1, found: 2 })
    ));
}
