use alloy_consensus::{SignableTransaction, Transaction, TypedTransaction};
use alloy_eips::eip7702::Authorization;
use alloy_primitives::{Address, B256, U256};
use edw_primitives::NetworkId;
use edw_signer_protocol::{ErrorObject, Method, Request, Response};
use serde::Serialize;

use crate::{RequestError, seed};

const NETWORKS: [NetworkId; 3] = [NetworkId::MAINNET, NetworkId::SEPOLIA, NetworkId::LOCAL];

#[derive(Debug)]
pub struct PendingRequest {
    id: u64,
    action: Action,
}

#[derive(Debug)]
pub enum Action {
    Pair,
    SignTransaction {
        address: Address,
        transaction: Box<TypedTransaction>,
    },
    SignAuthorization {
        address: Address,
        authorization: Authorization,
    },
}

impl PendingRequest {
    pub fn decode(bytes: &[u8]) -> Result<Self, RequestError> {
        let Request { id, method } = Request::decode(bytes)?;
        let action = match method {
            Method::Pair(request) => {
                if request.profiles != [seed::PROFILE] {
                    return Err(RequestError::UnsupportedProfiles { id });
                }
                Action::Pair
            }
            Method::SignTransaction {
                address,
                transaction,
            } => {
                let transaction = TypedTransaction::decode_unsigned(&mut transaction.as_ref())?;
                check_network(id, U256::from(transaction.chain_id().unwrap_or_default()))?;
                Action::SignTransaction {
                    address,
                    transaction: Box::new(transaction),
                }
            }
            Method::SignAuthorization {
                address,
                authorization,
            } => {
                check_network(id, authorization.chain_id)?;
                Action::SignAuthorization {
                    address,
                    authorization,
                }
            }
        };
        Ok(Self { id, action })
    }

    #[must_use]
    pub const fn action(&self) -> &Action {
        &self.action
    }

    pub fn approve(self, seed: &[u8; 64]) -> Result<Vec<u8>, RequestError> {
        match &self.action {
            Action::Pair => self.reply(Ok(seed::pairing(seed)?)),
            Action::SignTransaction {
                address,
                transaction,
            } => self.sign(seed, *address, &transaction.signature_hash()),
            Action::SignAuthorization {
                address,
                authorization,
            } => self.sign(seed, *address, &authorization.signature_hash()),
        }
    }

    pub fn decline(self) -> Result<Vec<u8>, RequestError> {
        self.reply::<()>(Err(ErrorObject::new(
            ErrorObject::USER_REJECTED,
            "declined on the signer",
        )))
    }

    fn sign(
        &self,
        seed: &[u8; 64],
        address: Address,
        hash: &B256,
    ) -> Result<Vec<u8>, RequestError> {
        let signature = seed::sign(seed, address, hash)?.ok_or(RequestError::UnknownAddress {
            id: self.id,
            address,
        })?;
        self.reply(Ok(signature))
    }

    fn reply<T: Serialize>(
        &self,
        outcome: Result<T, ErrorObject>,
    ) -> Result<Vec<u8>, RequestError> {
        let id = self.id;
        Ok(Response { id, outcome }.encode()?)
    }
}

fn check_network(id: u64, chain_id: U256) -> Result<(), RequestError> {
    if NETWORKS
        .iter()
        .any(|network| chain_id == U256::from(network.0))
    {
        Ok(())
    } else {
        Err(RequestError::UnknownNetwork { id, chain_id })
    }
}
