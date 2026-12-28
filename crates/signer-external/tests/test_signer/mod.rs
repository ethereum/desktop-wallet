use std::{
    str::FromStr,
    sync::atomic::{AtomicUsize, Ordering},
};

use alloy_consensus::{SignableTransaction, Transaction, TypedTransaction};
use alloy_primitives::{Address, B256};
use alloy_signer::SignerSync;
use alloy_signer_local::PrivateKeySigner;
use bip32::{DerivationPath, XPrv};
use edw_signer_external::{ExternalSignerError, Transport};
use edw_signer_protocol::{
    EcdsaSignature, ErrorObject, Method, Pairing, PairingRequest, ProfileKey, Request, Response,
};

const PHRASE: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

pub struct TestSigner {
    chain_id: u64,
    signatures: AtomicUsize,
}

pub struct Scripted<F>(pub F);

impl TestSigner {
    pub fn new(chain_id: u64) -> Self {
        Self {
            chain_id,
            signatures: AtomicUsize::new(0),
        }
    }

    pub fn signatures(&self) -> usize {
        self.signatures.load(Ordering::Relaxed)
    }

    fn sign(
        &self,
        address: Address,
        chain_id: u64,
        hash: &B256,
    ) -> Result<EcdsaSignature, ErrorObject> {
        if chain_id != self.chain_id {
            return Err(refused("unknown chain id"));
        }
        if address != key().address() {
            return Err(refused("unknown address"));
        }
        self.signatures.fetch_add(1, Ordering::Relaxed);
        Ok(key().sign_hash_sync(hash).unwrap().into())
    }
}

#[async_trait::async_trait]
impl Transport for TestSigner {
    async fn exchange(&self, request: &[u8]) -> Result<Vec<u8>, ExternalSignerError> {
        let Request { id, method } = Request::decode(request)?;
        let reply = match method {
            Method::Pair(PairingRequest { profiles }) => reply(id, Ok(pairing(&profiles))),
            Method::SignTransaction {
                address,
                transaction,
            } => {
                let transaction =
                    TypedTransaction::decode_unsigned(&mut transaction.as_ref()).unwrap();
                let chain_id = transaction.chain_id().unwrap();
                reply(
                    id,
                    self.sign(address, chain_id, &transaction.signature_hash()),
                )
            }
            Method::SignAuthorization {
                address,
                authorization,
            } => {
                let chain_id = authorization.chain_id.to();
                reply(
                    id,
                    self.sign(address, chain_id, &authorization.signature_hash()),
                )
            }
        };
        Ok(reply)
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

fn refused(message: &str) -> ErrorObject {
    ErrorObject::new(ErrorObject::INVALID_PARAMS, message)
}

fn derive(path: &str) -> XPrv {
    let seed = bip39::Mnemonic::parse(PHRASE).unwrap().to_seed("");
    XPrv::derive_from_path(seed, &DerivationPath::from_str(path).unwrap()).unwrap()
}
