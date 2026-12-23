#![expect(clippy::unwrap_used, reason = "test helpers panic on a broken fixture")]

use std::str::FromStr;

use alloy_consensus::{SignableTransaction, TxEip1559};
use alloy_eips::eip7702::Authorization;
use alloy_primitives::{Address, TxKind, U256, address};
use alloy_signer::SignerSync;
use alloy_signer_local::PrivateKeySigner;
use bip32::{DerivationPath, XPrv};
use edw_signer_protocol::{
    EcdsaSignature, ErrorObject, Method, Pairing, PairingRequest, ProfileKey, Request, Response,
};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const RECIPIENT: Address = address!("0x00000000000000000000000000000000000000aa");
const SIMPLE_7702_ACCOUNT: Address = address!("0xe6Cae83BdE06E4c305530e199D7217f42808555B");

fn derive(path: &str) -> XPrv {
    let seed = bip39::Mnemonic::parse(PHRASE).unwrap().to_seed("");
    XPrv::derive_from_path(seed, &DerivationPath::from_str(path).unwrap()).unwrap()
}

fn signer() -> PrivateKeySigner {
    PrivateKeySigner::from_slice(&derive("m/44'/60'/0'/0/0").to_bytes()).unwrap()
}

fn transaction() -> TxEip1559 {
    TxEip1559 {
        chain_id: 1,
        nonce: 0,
        gas_limit: 21_000,
        max_fee_per_gas: 30_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        to: TxKind::Call(RECIPIENT),
        value: U256::from(10_000_000_000_000_000_u64),
        ..TxEip1559::default()
    }
}

fn assert_request(vector: &str, request: &Request) {
    let bytes = vector.trim_end().as_bytes();
    assert_eq!(request.encode(), bytes);
    assert_eq!(&Request::decode(bytes).unwrap(), request);
}

fn assert_response<T>(vector: &str, response: &Response<T>)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let bytes = vector.trim_end().as_bytes();
    assert_eq!(response.encode().unwrap(), bytes);
    assert_eq!(&Response::<T>::decode(bytes).unwrap(), response);
}

#[test]
fn pair_request() {
    let request = Request {
        id: 1,
        method: Method::Pair(PairingRequest {
            profiles: vec![0, 1],
        }),
    };
    assert_request(include_str!("vectors/pair-request.json"), &request);
}

#[test]
fn pair_response() {
    let response = Response {
        id: 1,
        outcome: Ok(Pairing::new(
            signer().address(),
            vec![
                ProfileKey::new(0, derive("m/44'/60'/0'").public_key()).unwrap(),
                ProfileKey::new(1, derive("m/44'/60'/1'").public_key()).unwrap(),
            ],
        )
        .unwrap()),
    };
    assert_response(include_str!("vectors/pair-response.json"), &response);
}

#[test]
fn sign_transaction_request() {
    let request = Request {
        id: 2,
        method: Method::SignTransaction {
            address: signer().address(),
            transaction: transaction().encoded_for_signing().into(),
        },
    };
    assert_request(
        include_str!("vectors/sign-transaction-request.json"),
        &request,
    );
}

#[test]
fn signature_response() {
    let signature = signer()
        .sign_hash_sync(&transaction().signature_hash())
        .unwrap();
    let response = Response {
        id: 2,
        outcome: Ok(EcdsaSignature::from(signature)),
    };
    assert_response(include_str!("vectors/signature-response.json"), &response);
}

#[test]
fn sign_authorization_request() {
    let request = Request {
        id: 5,
        method: Method::SignAuthorization {
            address: signer().address(),
            authorization: Authorization {
                chain_id: U256::from(1),
                address: SIMPLE_7702_ACCOUNT,
                nonce: 0,
            },
        },
    };
    assert_request(
        include_str!("vectors/sign-authorization-request.json"),
        &request,
    );
}

#[test]
fn rejected_response() {
    let response: Response<EcdsaSignature> = Response {
        id: 5,
        outcome: Err(ErrorObject::new(
            ErrorObject::USER_REJECTED,
            "declined on the signer",
        )),
    };
    assert_response(include_str!("vectors/rejected-response.json"), &response);
}
