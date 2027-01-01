#![expect(clippy::unwrap_used, reason = "test helpers panic on a broken fixture")]

use alloy_consensus::{SignableTransaction, TxEip1559};
use alloy_eips::eip7702::Authorization;
use alloy_primitives::{Address, Signature, U256, address};
use edw_signer_protocol::{EcdsaSignature, ErrorObject, Method, PairingRequest, Request, Response};
use edw_signer_responder::{PendingRequest, RequestError};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const SECOND_ADDRESS: Address = address!("0x6Fac4D18c912343BF86fa7049364Dd4E424Ab9C0");

fn seed() -> [u8; 64] {
    bip39::Mnemonic::parse(PHRASE).unwrap().to_seed("")
}

fn transaction(chain_id: u64) -> TxEip1559 {
    TxEip1559 {
        chain_id,
        ..TxEip1559::default()
    }
}

fn sign_transaction(address: Address, chain_id: u64) -> Method {
    Method::SignTransaction {
        address,
        transaction: transaction(chain_id).encoded_for_signing().into(),
    }
}

fn decode(method: Method) -> Result<PendingRequest, RequestError> {
    PendingRequest::decode(&Request { id: 7, method }.encode())
}

fn refusal(error: &RequestError) -> (u64, i64) {
    let reply = Response::<()>::decode(&error.reply().unwrap()).unwrap();
    (reply.id, reply.outcome.unwrap_err().code)
}

#[test]
fn a_later_address_signs_with_its_own_key() {
    let request = decode(sign_transaction(SECOND_ADDRESS, 1)).unwrap();
    let reply = request.approve(&seed()).unwrap();

    let signature = Response::<EcdsaSignature>::decode(&reply).unwrap().outcome;
    let signer = Signature::from(signature.unwrap())
        .recover_address_from_prehash(&transaction(1).signature_hash());
    assert_eq!(signer.unwrap(), SECOND_ADDRESS);
}

#[test]
fn an_address_of_another_seed_is_refused() {
    let request = decode(sign_transaction(Address::ZERO, 1)).unwrap();
    let error = request.approve(&seed()).unwrap_err();
    assert_eq!(refusal(&error), (7, ErrorObject::INVALID_PARAMS));
}

#[test]
fn a_transaction_for_an_unknown_network_is_refused() {
    let error = decode(sign_transaction(SECOND_ADDRESS, 10)).unwrap_err();
    assert_eq!(refusal(&error), (7, ErrorObject::INVALID_PARAMS));
}

#[test]
fn an_authorization_for_an_unknown_network_is_refused() {
    let error = decode(Method::SignAuthorization {
        address: SECOND_ADDRESS,
        authorization: Authorization {
            chain_id: U256::from(10),
            address: Address::ZERO,
            nonce: 0,
        },
    })
    .unwrap_err();
    assert_eq!(refusal(&error), (7, ErrorObject::INVALID_PARAMS));
}

#[test]
fn a_profile_whose_addresses_cannot_sign_is_not_paired() {
    let error = decode(Method::Pair(PairingRequest { profiles: vec![1] })).unwrap_err();
    assert_eq!(refusal(&error), (7, ErrorObject::INVALID_PARAMS));
}

#[test]
fn an_unknown_method_is_answered_as_unsupported() {
    let request = br#"{"jsonrpc":"2.0","version":1,"id":7,"method":"edw_signHash"}"#;
    let error = PendingRequest::decode(request).unwrap_err();
    assert_eq!(refusal(&error), (7, ErrorObject::UNSUPPORTED_METHOD));
}

#[test]
fn an_unsupported_protocol_version_is_answered() {
    let request = br#"{"jsonrpc":"2.0","version":2,"id":7,"method":"edw_pair"}"#;
    let error = PendingRequest::decode(request).unwrap_err();
    assert_eq!(refusal(&error), (7, ErrorObject::INVALID_PARAMS));
}

#[test]
fn a_decline_is_answered_as_a_rejection() {
    let request = decode(sign_transaction(SECOND_ADDRESS, 1)).unwrap();
    let reply = Response::<()>::decode(&request.decline().unwrap()).unwrap();
    assert_eq!(reply.outcome.unwrap_err().code, ErrorObject::USER_REJECTED);
}
