use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, AeadCore, OsRng, Payload, rand_core::RngCore},
};
use zeroize::{ZeroizeOnDrop, Zeroizing};

use crate::StoreError;

/// Header and ciphertext format version.
pub const STORE_VERSION: u8 = 2;

const RECORD_AAD_DOMAIN: &[u8] = b"edw:record:";

const SLOT_AAD_DOMAIN: &[u8] = b"edw:slot:";

pub const KEY_LEN: usize = 32;

const NONCE_LEN: usize = 24;

/// Root key for record derivation.
#[derive(ZeroizeOnDrop)]
pub struct DataKey([u8; KEY_LEN]);

/// Seals one record's value, bound to the record's path.
pub struct RecordKey(pub Zeroizing<[u8; KEY_LEN]>);

/// Wraps the data key into a slot, bound to the slot's kind.
pub struct WrappingKey(pub Zeroizing<[u8; KEY_LEN]>);

/// What a sealed value is bound to.
///
/// The domain keeps record AAD apart from slot AAD. Without it, an unscoped record named
/// `argon2id-password` would share AAD with the password slot.
enum Aad<'a> {
    Record(&'a [u8]),
    Slot(&'a str),
}

impl DataKey {
    pub fn random() -> Self {
        let mut key = [0u8; KEY_LEN];
        OsRng.fill_bytes(&mut key);
        Self(key)
    }

    pub fn expose(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    fn from_slice(bytes: &[u8]) -> Result<Self, StoreError> {
        let key: [u8; KEY_LEN] = bytes.try_into().map_err(|_| StoreError::Corrupt)?;
        Ok(Self(key))
    }
}

impl RecordKey {
    pub fn seal(&self, path: &[u8], value: &[u8]) -> Result<Vec<u8>, StoreError> {
        seal(&self.0, &Aad::Record(path), value)
    }

    pub fn open(&self, path: &[u8], blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, StoreError> {
        open(&self.0, &Aad::Record(path), blob)
    }
}

impl WrappingKey {
    pub fn wrap(&self, kind: &str, data_key: &DataKey) -> Result<Vec<u8>, StoreError> {
        seal(&self.0, &Aad::Slot(kind), data_key.expose())
    }

    pub fn unwrap(&self, kind: &str, wrapped: &[u8]) -> Result<DataKey, StoreError> {
        DataKey::from_slice(&open(&self.0, &Aad::Slot(kind), wrapped)?)
    }
}

impl Aad<'_> {
    fn bytes(&self) -> Vec<u8> {
        let (domain, context) = match self {
            Self::Record(key) => (RECORD_AAD_DOMAIN, *key),
            Self::Slot(kind) => (SLOT_AAD_DOMAIN, kind.as_bytes()),
        };
        let mut aad = Vec::with_capacity(1 + domain.len() + context.len());
        aad.push(STORE_VERSION);
        aad.extend_from_slice(domain);
        aad.extend_from_slice(context);
        aad
    }
}

fn seal(key: &[u8; KEY_LEN], aad: &Aad, plaintext: &[u8]) -> Result<Vec<u8>, StoreError> {
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let ciphertext = cipher(key)?
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext,
                aad: &aad.bytes(),
            },
        )
        .map_err(|_| StoreError::Corrupt)?;

    let mut blob = Vec::with_capacity(1 + NONCE_LEN + ciphertext.len());
    blob.push(STORE_VERSION);
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&ciphertext);
    Ok(blob)
}

fn open(key: &[u8; KEY_LEN], aad: &Aad, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, StoreError> {
    let Some((&version, rest)) = blob.split_first() else {
        return Err(StoreError::Corrupt);
    };
    if version != STORE_VERSION {
        return Err(StoreError::UnsupportedVersion(version));
    }
    if rest.len() < NONCE_LEN {
        return Err(StoreError::Corrupt);
    }
    let (nonce, ciphertext) = rest.split_at(NONCE_LEN);
    let nonce: [u8; NONCE_LEN] = nonce.try_into().map_err(|_| StoreError::Corrupt)?;

    let plaintext = cipher(key)?
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: ciphertext,
                aad: &aad.bytes(),
            },
        )
        .map_err(|_| StoreError::Corrupt)?;
    Ok(Zeroizing::new(plaintext))
}

fn cipher(key: &[u8; KEY_LEN]) -> Result<XChaCha20Poly1305, StoreError> {
    XChaCha20Poly1305::new_from_slice(key).map_err(|_| StoreError::KeyDerivation)
}
