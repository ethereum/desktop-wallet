#![expect(clippy::unwrap_used, reason = "test helpers panic on a broken fixture")]

use std::{sync::Arc, time::Duration};

use alloy_consensus::{SignableTransaction, TxEip1559};
use alloy_eips::eip7702::Authorization;
use alloy_primitives::{Address, B256, Bytes, Signature, U256, uint};
use alloy_provider::Provider;
use alloy_signer::SignerSync;
use alloy_signer_local::PrivateKeySigner;
use edw_executor::Executor;
use edw_executor_simple::SimpleExecutor;
use edw_network::{NetworkEndpoint, SimpleNetworkEndpoint};
use edw_primitives::Call;
use edw_signer::{EcdsaSigner, SignerError};
use edw_signer_external::{ExternalSigner, ExternalSignerError, Transport, pair};
use edw_signer_protocol::{EcdsaSignature, ErrorObject, Request};
use kohaku_fork_kit::Fork;

use crate::test_signer::{Scripted, TestSigner, key, pairing, reply};

mod test_signer;

const SECP256K1_ORDER: U256 =
    uint!(0xfffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141_U256);

const MINING_TIMEOUT: Duration = Duration::from_secs(30);

fn signer(transport: impl Transport + 'static) -> ExternalSigner {
    ExternalSigner::new(key().address(), Arc::new(transport))
}

fn transaction(chain_id: u64) -> TxEip1559 {
    TxEip1559 {
        chain_id,
        ..TxEip1559::default()
    }
}

fn signature_from(key: &PrivateKeySigner) -> EcdsaSignature {
    let hash = transaction(1).signature_hash();
    key.sign_hash_sync(&hash).unwrap().into()
}

fn negated(signature: EcdsaSignature) -> EcdsaSignature {
    let signature = Signature::from(signature);
    Signature::new(
        signature.r(),
        SECP256K1_ORDER - signature.s(),
        !signature.v(),
    )
    .into()
}

async fn refused_with(code: i64, message: &'static str) -> SignerError {
    signer(Scripted(move |request: Request| {
        reply::<EcdsaSignature>(request.id, Err(ErrorObject::new(code, message)))
    }))
    .sign_transaction(&mut transaction(1))
    .await
    .unwrap_err()
}

fn external_error(error: SignerError) -> Option<ExternalSignerError> {
    let SignerError::Other(error) = error else {
        return None;
    };
    error.downcast().ok().map(|error| *error)
}

#[tokio::test]
async fn a_pairing_for_other_profiles_is_refused() {
    let external = Scripted(|request: Request| reply(request.id, Ok(pairing(&[0]))));
    assert!(matches!(
        pair(&[0, 1], &external).await,
        Err(ExternalSignerError::OtherProfiles { requested }) if requested == [0, 1]
    ));
}

#[tokio::test]
async fn a_decline_on_the_signer_is_a_rejection() {
    assert!(matches!(
        refused_with(ErrorObject::USER_REJECTED, "").await,
        SignerError::Rejected
    ));
}

#[tokio::test]
async fn a_method_the_signer_lacks_is_unsupported() {
    assert!(matches!(
        refused_with(ErrorObject::UNSUPPORTED_METHOD, "").await,
        SignerError::Unsupported
    ));
}

#[tokio::test]
async fn any_other_refusal_keeps_its_message_escaped() {
    let refusal = refused_with(ErrorObject::INVALID_PARAMS, "\u{1b}[2J\nsent").await;
    assert_eq!(
        external_error(refusal).unwrap().to_string(),
        r#"the external signer refused with code -32602: "\u{1b}[2J\nsent""#
    );
}

#[tokio::test]
async fn a_reply_to_another_request_is_refused() {
    let external = Scripted(|request: Request| reply(request.id + 1, Ok(signature_from(&key()))));
    let error = signer(external)
        .sign_transaction(&mut transaction(1))
        .await
        .unwrap_err();
    assert!(matches!(
        external_error(error),
        Some(ExternalSignerError::OtherRequest)
    ));
}

#[tokio::test]
async fn a_signature_from_another_key_is_refused() {
    let external = Scripted(|request: Request| {
        reply(request.id, Ok(signature_from(&PrivateKeySigner::random())))
    });
    let error = signer(external)
        .sign_transaction(&mut transaction(1))
        .await
        .unwrap_err();
    assert!(matches!(
        external_error(error),
        Some(ExternalSignerError::WrongSignature { expected }) if expected == key().address()
    ));
}

#[tokio::test]
async fn a_high_s_signature_is_returned_in_the_form_ethereum_accepts() {
    let low = signature_from(&key());
    let external = Scripted(move |request: Request| reply(request.id, Ok(negated(low))));
    let signature = signer(external)
        .sign_transaction(&mut transaction(1))
        .await
        .unwrap();
    assert_eq!(signature, low.into());
}

#[tokio::test]
async fn a_bare_hash_is_not_signed() {
    let external = Arc::new(TestSigner::new(1));
    let signer = ExternalSigner::new(key().address(), external.clone());
    assert!(matches!(
        signer.sign_hash(&B256::ZERO).await,
        Err(SignerError::Unsupported)
    ));
    assert_eq!(external.signatures(), 0);
}

#[tokio::test]
async fn a_transaction_is_signed_by_the_paired_key() {
    let signature = signer(TestSigner::new(1))
        .sign_transaction(&mut transaction(1))
        .await;
    assert!(signature.is_ok());
}

#[tokio::test]
async fn an_authorization_is_signed_by_the_paired_key() {
    let authorization = Authorization {
        chain_id: U256::from(1),
        address: Address::repeat_byte(1),
        nonce: 0,
    };
    let signature = signer(TestSigner::new(1))
        .sign_authorization(&authorization)
        .await;
    assert!(signature.is_ok());
}

#[tokio::test]
#[ignore = "run with `cargo test -- --ignored`"]
async fn a_paired_signer_signs_transfers_that_are_mined() -> Result<(), Box<dyn std::error::Error>>
{
    let fork = Fork::spawn().await?;
    // Deploys the `Simple7702Account` implementation.
    fork.entry_point().await?;
    let provider = fork.provider();
    let endpoint: Arc<dyn NetworkEndpoint> = Arc::new(SimpleNetworkEndpoint::new(provider.clone()));

    let external = Arc::new(TestSigner::new(fork.chain_id()));
    let address = pair(&[0], external.as_ref()).await?.seed_identity();
    fork.fund(address, U256::from(1_000_000_000_000_000_000_u64))
        .await?;
    let signer = Arc::new(ExternalSigner::new(address, external.clone()));
    let executor = SimpleExecutor::new(signer, endpoint).await?;

    let recipient = Address::repeat_byte(2);
    let value = U256::from(1234);
    let transfer = [Call::new(recipient, Bytes::new(), value)];
    // The first send also signs the delegation; the second finds it in place.
    for (sent, signatures) in [(value, 2), (value * U256::from(2), 3)] {
        let prepared = executor.prepare(&transfer).await?;
        let call = executor.execute(prepared).await?;
        let receipt = executor.await_call(call, MINING_TIMEOUT).await?;

        assert!(receipt.status);
        assert_eq!(provider.get_balance(recipient).await?, sent);
        assert_eq!(external.signatures(), signatures);
    }
    Ok(())
}
