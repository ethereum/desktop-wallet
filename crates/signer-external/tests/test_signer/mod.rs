use std::{
    str::FromStr,
    sync::atomic::{AtomicUsize, Ordering},
};

use alloy_signer_local::PrivateKeySigner;
use bip32::{DerivationPath, XPrv};
use edw_signer_external::{ExternalSignerError, Transport};
use edw_signer_protocol::{ErrorObject, Pairing, ProfileKey, Request, Response};
use edw_signer_responder::{Action, PendingRequest};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

#[derive(Default)]
pub struct TestSigner {
    signatures: AtomicUsize,
}

pub struct Scripted<F>(pub F);

impl TestSigner {
    pub fn signatures(&self) -> usize {
        self.signatures.load(Ordering::Relaxed)
    }
}

#[async_trait::async_trait]
impl Transport for TestSigner {
    async fn exchange(&self, request: &[u8]) -> Result<Vec<u8>, ExternalSignerError> {
        let request = PendingRequest::decode(request).unwrap();
        if !matches!(request.action(), Action::Pair) {
            self.signatures.fetch_add(1, Ordering::Relaxed);
        }
        Ok(request.approve(&seed()).unwrap())
    }
}

#[async_trait::async_trait]
impl<F: Fn(Request) -> Vec<u8> + Send + Sync> Transport for Scripted<F> {
    async fn exchange(&self, request: &[u8]) -> Result<Vec<u8>, ExternalSignerError> {
        Ok(self.0(Request::decode(request)?))
    }
}

pub fn key() -> PrivateKeySigner {
    PrivateKeySigner::from_slice(&derive("m/44'/60'/0'/0/0").to_bytes()).unwrap()
}

pub fn pairing(profiles: &[u32]) -> Pairing {
    let keys = profiles
        .iter()
        .map(|index| {
            let xpub = derive(&format!("m/44'/60'/{index}'")).public_key();
            ProfileKey::new(*index, xpub).unwrap()
        })
        .collect();
    Pairing::new(key().address(), keys).unwrap()
}

pub fn reply<T: serde::Serialize>(id: u64, outcome: Result<T, ErrorObject>) -> Vec<u8> {
    Response { id, outcome }.encode().unwrap()
}

fn seed() -> [u8; 64] {
    bip39::Mnemonic::parse(PHRASE).unwrap().to_seed("")
}

fn derive(path: &str) -> XPrv {
    XPrv::derive_from_path(seed(), &DerivationPath::from_str(path).unwrap()).unwrap()
}
