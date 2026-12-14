use std::{
    collections::HashMap,
    sync::{
        Arc, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};

use alloy_consensus::SignableTransaction;
use alloy_dyn_abi::TypedData;
use alloy_eips::eip7702::Authorization;
use alloy_network::TxSigner;
use alloy_primitives::{Address, B256, ChainId, Signature, address};
use alloy_signer::Signer as AlloySigner;
use alloy_signer_ledger::{
    HDPath, LedgerError, LedgerSigner,
    coins_ledger::{
        common::APDUResponseCodes,
        errors::LedgerError as TransportError,
        transports::{Ledger, LedgerAsync, native::NativeTransportError},
    },
};
use alloy_sol_types::{Eip712Domain, SolStruct};
use futures::lock::Mutex;
use zeroize::Zeroizing;

use crate::{
    mnemonic::{
        self, MnemonicError,
        scan::{EoaScan, scan_with},
    },
    network::NetworkEndpoint,
    signer::{Signer, SignerError, SignerId},
};

pub const LEDGER_SIGNER_TAG: &str = "ledger-signer";

/// The only EIP-7702 delegate EDW Signer signs for, a `Simple7702Account`.
pub const LEDGER_7702_DELEGATE: Address = address!("0x4Cd241E8d1510e30b2076397afc7508Ae59C66c9");

const HARDENED: u32 = 1 << 31;

/// One connection to a Ledger, which every signer on it shares.
///
/// Opening the device a second time while a connection is open locks it, so one command makes
/// all of its signers from one connection.
#[derive(Clone)]
pub struct LedgerDevice {
    transport: Arc<Mutex<Ledger>>,
    requests: Requests,
}

/// A [`Signer`] for one standard address on a connected Ledger.
///
/// Not registered with the signer factory, so an executor or vault cannot be persisted over it.
pub struct LedgerAccount {
    signer: LedgerSigner,
    requests: Requests,
}

/// The Tornado note key of one profile on a connected Ledger.
///
/// A repeated message is signed from memory, wiped when the signer is dropped. Only EDW Signer
/// derives the note key, and it signs only with Blind signing on.
pub struct LedgerNoteSigner {
    signer: LedgerSigner,
    requests: Requests,
    signatures: SignatureCache,
}

/// Numbers the requests made on one connection, so each can be matched to the device's screen.
#[derive(Clone, Default)]
struct Requests(Arc<AtomicUsize>);

/// Note signatures by EIP-712 signing hash, so a command asks the device once per note.
///
/// Boxed, so a growing table moves pointers and leaves no copy of a signature behind.
#[derive(Default)]
struct SignatureCache(std::sync::Mutex<HashMap<B256, Box<Zeroizing<[u8; 65]>>>>);

struct TypedDataRequest {
    hash: B256,
    domain: B256,
    message: B256,
}

#[derive(Debug, thiserror::Error)]
pub enum LedgerAccountError {
    #[error(transparent)]
    Device(LedgerError),
    #[error("the Ledger is not ready; connect it, unlock it, and open EDW Signer")]
    NotReady,
    #[error("the Ledger did not sign")]
    Signing(#[source] alloy_signer::Error),
    #[error("rejected on the Ledger")]
    Rejected,
    #[error("the Ledger refused to sign; turn on Blind signing in EDW Signer's settings")]
    BlindSigningOff,
    #[error(
        "the Ledger did not sign the EIP-7702 delegation; unlock it, open EDW Signer, and turn on Smart accounts in its settings"
    )]
    DelegationOff,
    #[error("the connected Ledger is not the one this profile was created from")]
    WrongDevice,
    #[error("derivation index {0} is too large; it must be below 2^31")]
    Index(u32),
    #[error(transparent)]
    Scan(#[from] MnemonicError),
}

impl LedgerDevice {
    /// Connects to the first Ledger found.
    ///
    /// # Errors
    /// Returns [`LedgerAccountError::NotReady`] if no Ledger is found, and
    /// [`LedgerAccountError::Device`] for any other device failure.
    pub async fn connect() -> Result<Self, LedgerAccountError> {
        let transport = Ledger::init().await.map_err(LedgerError::LedgerError)?;
        Ok(Self {
            transport: Arc::new(Mutex::new(transport)),
            requests: Requests::default(),
        })
    }

    /// The signer for address `address_index` of `profile_index`.
    ///
    /// # Errors
    /// As [`LedgerAccount::standard_address`].
    pub async fn account(
        &self,
        address_index: u32,
        profile_index: u32,
    ) -> Result<LedgerAccount, LedgerAccountError> {
        let signer = self
            .signer(standard_path(address_index, profile_index)?)
            .await?;
        Ok(LedgerAccount {
            signer,
            requests: self.requests.clone(),
        })
    }

    /// The signer for the Tornado note key of `profile_index`.
    ///
    /// # Errors
    /// As [`Self::account`].
    pub async fn note_signer(
        &self,
        profile_index: u32,
    ) -> Result<LedgerNoteSigner, LedgerAccountError> {
        let signer = self
            .signer(note_path(profile_index)?)
            .await
            .map_err(note_key_error)?;
        Ok(LedgerNoteSigner {
            signer,
            requests: self.requests.clone(),
            signatures: SignatureCache::default(),
        })
    }

    /// The device's address at `m/44'/60'/0'/0/0`, which tells one seed from another.
    ///
    /// # Errors
    /// As [`Self::account`].
    pub async fn identity(&self) -> Result<Address, LedgerAccountError> {
        Ok(AlloySigner::address(
            &self.signer(standard_path(0, 0)?).await?,
        ))
    }

    async fn signer(&self, path: HDPath) -> Result<LedgerSigner, LedgerAccountError> {
        Ok(LedgerSigner::new_with_transport(path, None, self.transport.clone()).await?)
    }
}

impl LedgerAccount {
    /// Reads a standard address from the device, without a prompt on it.
    ///
    /// # Errors
    /// Returns [`LedgerAccountError::NotReady`] if the device is locked or EDW Signer is closed,
    /// [`LedgerAccountError::Index`] if an index is 2^31 or more, and
    /// [`LedgerAccountError::Device`] for any other device failure.
    pub async fn standard_address(
        &self,
        address_index: u32,
        profile_index: u32,
    ) -> Result<Address, LedgerAccountError> {
        Ok(self
            .signer
            .get_address_with_path(&standard_path(address_index, profile_index)?)
            .await?)
    }

    /// [`crate::mnemonic::Mnemonic::scan_standard_eoas`], reading each address from the device.
    ///
    /// # Errors
    /// As [`Self::standard_address`], or [`LedgerAccountError::Scan`] if `endpoint` cannot report
    /// an address's activity.
    pub async fn scan_standard_eoas(
        &self,
        profile_index: u32,
        endpoint: &dyn NetworkEndpoint,
    ) -> Result<EoaScan, LedgerAccountError> {
        scan_with(
            |address_index| self.standard_address(address_index, profile_index),
            |address| async move {
                Ok(endpoint
                    .has_activity(address)
                    .await
                    .map_err(MnemonicError::from)?)
            },
        )
        .await
    }
}

impl LedgerNoteSigner {
    async fn sign_once(
        &self,
        request: TypedDataRequest,
        sign: impl Future<Output = alloy_signer::Result<Signature>>,
    ) -> alloy_signer::Result<Signature> {
        if let Some(signature) = self.signatures.get(&request.hash) {
            return Ok(signature);
        }
        self.requests
            .announce(&typed_data_request(request.domain, request.message));
        let signature = sign
            .await
            .map_err(|error| alloy_signer::Error::other(typed_data_error(error)))?;
        if signature.recover_address_from_prehash(&request.hash)? != self.address() {
            return Err(alloy_signer::Error::other(LedgerAccountError::WrongDevice));
        }
        self.signatures.insert(request.hash, &signature);
        Ok(signature)
    }
}

#[async_trait::async_trait]
impl AlloySigner for LedgerNoteSigner {
    async fn sign_hash(&self, hash: &B256) -> alloy_signer::Result<Signature> {
        self.signer.sign_hash(hash).await
    }

    async fn sign_typed_data<T: SolStruct + Send + Sync>(
        &self,
        payload: &T,
        domain: &Eip712Domain,
    ) -> alloy_signer::Result<Signature> {
        let request = TypedDataRequest {
            hash: payload.eip712_signing_hash(domain),
            domain: domain.separator(),
            message: payload.eip712_hash_struct(),
        };
        self.sign_once(request, self.signer.sign_typed_data(payload, domain))
            .await
    }

    async fn sign_dynamic_typed_data(
        &self,
        payload: &TypedData,
    ) -> alloy_signer::Result<Signature> {
        let request = TypedDataRequest {
            hash: payload.eip712_signing_hash()?,
            domain: payload.domain.separator(),
            message: payload.hash_struct()?,
        };
        self.sign_once(request, self.signer.sign_dynamic_typed_data(payload))
            .await
    }

    fn address(&self) -> Address {
        AlloySigner::address(&self.signer)
    }

    fn chain_id(&self) -> Option<ChainId> {
        AlloySigner::chain_id(&self.signer)
    }

    fn set_chain_id(&mut self, chain_id: Option<ChainId>) {
        AlloySigner::set_chain_id(&mut self.signer, chain_id);
    }
}

#[async_trait::async_trait]
impl Signer for LedgerAccount {
    fn tag(&self) -> &'static str {
        LEDGER_SIGNER_TAG
    }

    fn id(&self) -> SignerId {
        SignerId::Address(self.address())
    }

    fn address(&self) -> Address {
        AlloySigner::address(&self.signer)
    }

    async fn personal_sign(&self, message: &[u8]) -> Result<Signature, SignerError> {
        self.requests.announce("message");
        let signature = self
            .signer
            .sign_message(message)
            .await
            .map_err(signing_error)?;
        Ok(signature)
    }

    async fn sign_typed_data(&self, data: &TypedData) -> Result<Signature, SignerError> {
        let message = data
            .hash_struct()
            .map_err(|error| SignerError::Other(Box::new(error)))?;
        self.requests
            .announce(&typed_data_request(data.domain.separator(), message));
        let signature = self
            .signer
            .sign_dynamic_typed_data(data)
            .await
            .map_err(typed_data_error)?;
        Ok(signature)
    }

    async fn sign_transaction(
        &self,
        tx: &mut dyn SignableTransaction<Signature>,
    ) -> Result<Signature, SignerError> {
        self.requests.announce("transaction");
        let signature = TxSigner::sign_transaction(&self.signer, tx)
            .await
            .map_err(signing_error)?;
        Ok(signature)
    }

    async fn sign_authorization(
        &self,
        authorization: &Authorization,
    ) -> Result<Signature, SignerError> {
        self.requests
            .announce(&format!("EIP-7702 delegation to {}", authorization.address));
        let signature = self
            .signer
            .sign_auth(authorization)
            .await
            .map_err(authorization_error)?;
        Ok(signature)
    }
}

impl From<LedgerError> for LedgerAccountError {
    fn from(error: LedgerError) -> Self {
        if is_not_ready(&error) {
            Self::NotReady
        } else {
            Self::Device(error)
        }
    }
}

impl From<LedgerAccountError> for SignerError {
    fn from(err: LedgerAccountError) -> Self {
        match err {
            LedgerAccountError::Rejected => SignerError::Rejected,
            err => SignerError::Other(Box::new(err)),
        }
    }
}

impl Requests {
    fn next(&self) -> usize {
        self.0.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn announce(&self, request: &str) {
        eprintln!("Ledger request {}: {request}", self.next());
    }
}

impl SignatureCache {
    fn get(&self, hash: &B256) -> Option<Signature> {
        let signatures = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let bytes = signatures.get(hash)?;
        Signature::from_raw_array(bytes).ok()
    }

    fn insert(&self, hash: B256, signature: &Signature) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(hash, Box::new(Zeroizing::new(signature.as_bytes())));
    }
}

fn device_failure(error: &alloy_signer::Error) -> Option<&LedgerError> {
    match error {
        alloy_signer::Error::Other(source) => source.downcast_ref::<LedgerError>(),
        _ => None,
    }
}

/// EDW Signer answers a denial on the device with status `0x6985`.
fn signing_error(error: alloy_signer::Error) -> LedgerAccountError {
    match device_failure(&error) {
        Some(LedgerError::LedgerError(TransportError::BadRetcode(
            APDUResponseCodes::ConditionsNotSatisfied,
        ))) => LedgerAccountError::Rejected,
        Some(device) if is_not_ready(device) => LedgerAccountError::NotReady,
        _ => LedgerAccountError::Signing(error),
    }
}

/// EDW Signer answers typed data with status `0x6A80` while Blind signing is off.
fn typed_data_error(error: alloy_signer::Error) -> LedgerAccountError {
    match device_failure(&error) {
        Some(LedgerError::LedgerError(TransportError::BadRetcode(
            APDUResponseCodes::InvalidData,
        ))) => LedgerAccountError::BlindSigningOff,
        _ => signing_error(error),
    }
}

/// EDW Signer answers `0x6980` with Smart accounts off, which the signer reports as an empty
/// response, as it does for a locked device or no app open. The store Ethereum app from 1.24.0
/// answers `0x6D00`.
fn authorization_error(error: LedgerError) -> LedgerAccountError {
    match error {
        LedgerError::LedgerError(TransportError::BadRetcode(
            APDUResponseCodes::ConditionsNotSatisfied,
        )) => LedgerAccountError::Rejected,
        LedgerError::UnexpectedNullResponse
        | LedgerError::LedgerError(TransportError::BadRetcode(
            APDUResponseCodes::InsNotSupported,
        )) => LedgerAccountError::DelegationOff,
        error => error.into(),
    }
}

/// The store Ethereum app refuses the note path with `0x6A80`.
fn note_key_error(error: LedgerAccountError) -> LedgerAccountError {
    match error {
        LedgerAccountError::Device(LedgerError::LedgerError(TransportError::BadRetcode(
            APDUResponseCodes::InvalidData,
        ))) => LedgerAccountError::NotReady,
        error => error,
    }
}

/// A locked Ledger is not found, and with no app open the signer reports the status as an empty
/// response. The transport names `0x6804` a locked device, and `0x6D00` and `0x6E00` reject an
/// instruction or class the open app does not know.
fn is_not_ready(error: &LedgerError) -> bool {
    matches!(
        error,
        LedgerError::UnexpectedNullResponse
            | LedgerError::LedgerError(
                TransportError::NativeTransportError(NativeTransportError::DeviceNotFound)
                    | TransportError::BadRetcode(
                        APDUResponseCodes::UnlockDeviceError
                            | APDUResponseCodes::ClaNotSupported
                            | APDUResponseCodes::InsNotSupported
                    )
            )
    )
}

/// What EDW Signer shows for typed data with Blind signing on.
fn typed_data_request(domain: B256, message: B256) -> String {
    format!("Domain hash {domain}, Message hash {message}")
}

fn standard_path(address_index: u32, profile_index: u32) -> Result<HDPath, LedgerAccountError> {
    check_unhardened(address_index)?;
    check_unhardened(profile_index)?;
    Ok(HDPath::Other(format!(
        "m/44'/60'/{profile_index}'/0/{address_index}"
    )))
}

fn note_path(profile_index: u32) -> Result<HDPath, LedgerAccountError> {
    check_unhardened(profile_index)?;
    Ok(HDPath::Other(mnemonic::note_path(profile_index)))
}

fn check_unhardened(index: u32) -> Result<(), LedgerAccountError> {
    if index >= HARDENED {
        return Err(LedgerAccountError::Index(index));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device_status(code: APDUResponseCodes) -> alloy_signer::Error {
        alloy_signer::Error::other(LedgerError::LedgerError(TransportError::BadRetcode(code)))
    }

    #[test]
    fn a_cached_signature_recovers_the_same_signer() {
        let key = alloy_signer_local::PrivateKeySigner::from_slice(&[1; 32]).unwrap();
        let hash = B256::repeat_byte(7);
        let cache = SignatureCache::default();
        cache.insert(
            hash,
            &alloy_signer::SignerSync::sign_hash_sync(&key, &hash).unwrap(),
        );

        let cached = cache.get(&hash).unwrap();

        assert_eq!(
            cached.recover_address_from_prehash(&hash).unwrap(),
            key.address()
        );
    }

    #[test]
    fn an_authorization_denied_on_the_device_is_a_rejection() {
        let error = authorization_error(LedgerError::LedgerError(TransportError::BadRetcode(
            APDUResponseCodes::ConditionsNotSatisfied,
        )));

        assert!(matches!(error, LedgerAccountError::Rejected));
    }

    #[test]
    fn an_authorization_the_app_cannot_sign_is_delegation_off() {
        let smart_accounts_off = authorization_error(LedgerError::UnexpectedNullResponse);
        let unsupported = authorization_error(LedgerError::LedgerError(
            TransportError::BadRetcode(APDUResponseCodes::InsNotSupported),
        ));

        assert!(matches!(
            smart_accounts_off,
            LedgerAccountError::DelegationOff
        ));
        assert!(matches!(unsupported, LedgerAccountError::DelegationOff));
    }

    #[test]
    fn a_denial_on_the_device_is_a_rejection() {
        let error = SignerError::from(signing_error(device_status(
            APDUResponseCodes::ConditionsNotSatisfied,
        )));

        assert!(matches!(error, SignerError::Rejected));
    }

    #[test]
    fn typed_data_refused_as_invalid_is_blind_signing_off() {
        let error = typed_data_error(device_status(APDUResponseCodes::InvalidData));

        assert!(matches!(error, LedgerAccountError::BlindSigningOff));
    }

    #[test]
    fn the_note_path_refused_by_another_app_is_not_ready() {
        let error = note_key_error(LedgerAccountError::from(LedgerError::LedgerError(
            TransportError::BadRetcode(APDUResponseCodes::InvalidData),
        )));

        assert!(matches!(error, LedgerAccountError::NotReady));
    }

    #[test]
    fn a_closed_ethereum_app_is_not_ready() {
        let error = LedgerAccountError::from(LedgerError::UnexpectedNullResponse);

        assert!(matches!(error, LedgerAccountError::NotReady));
    }

    #[test]
    fn a_locked_or_missing_device_is_not_ready() {
        let error = LedgerAccountError::from(LedgerError::LedgerError(
            TransportError::NativeTransportError(NativeTransportError::DeviceNotFound),
        ));

        assert!(matches!(error, LedgerAccountError::NotReady));
    }

    #[test]
    fn a_device_reporting_itself_locked_while_signing_is_not_ready() {
        let error = signing_error(device_status(APDUResponseCodes::UnlockDeviceError));

        assert!(matches!(error, LedgerAccountError::NotReady));
    }

    #[test]
    fn another_app_open_is_not_ready() {
        let error = LedgerAccountError::from(LedgerError::LedgerError(TransportError::BadRetcode(
            APDUResponseCodes::ClaNotSupported,
        )));

        assert!(matches!(error, LedgerAccountError::NotReady));
    }

    #[test]
    fn the_standard_path_puts_the_profile_before_the_address() {
        assert_eq!(standard_path(2, 1).unwrap().to_string(), "m/44'/60'/1'/0/2");
    }

    #[test]
    fn a_hardened_address_index_is_refused() {
        let error = standard_path(HARDENED, 0).unwrap_err();

        assert!(matches!(error, LedgerAccountError::Index(index) if index == HARDENED));
    }

    #[test]
    fn any_other_device_status_stays_a_signing_error() {
        let error = signing_error(device_status(APDUResponseCodes::InvalidData));

        assert!(matches!(error, LedgerAccountError::Signing(_)));
    }
}
