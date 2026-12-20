//! Encryption at rest for any [`crate::Backend`].

use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

pub use self::{
    keystore::{HEADER_KEY, KeystoreError, KeystoreHeader},
    sealing::STORE_VERSION,
};
use self::{
    keystore::{HEADER_MAGIC, KeySource},
    password::{PASSWORD_SLOT_KIND, PasswordKeySource},
    sealing::{DataKey, KEY_LEN, RecordKey},
};
use crate::StoreError;

mod keystore;
mod password;
mod sealing;

const RECORD_KEY_INFO: &[u8] = b"edw:record-key:v1";

const STORAGE_KEY_INFO: &[u8] = b"edw:storage-key:v1";

/// Blinds the key and seals the value of every record.
pub struct RecordCipher {
    data_key: DataKey,
}

impl RecordCipher {
    /// Creates a fresh data key and keystore header with the given password.
    pub async fn create(password: &[u8]) -> Result<(Self, KeystoreHeader), StoreError> {
        Self::create_with(&PasswordKeySource::new(password)?).await
    }

    /// Recovers the data key from a keystore header with the given password.
    pub async fn unlock(header: &KeystoreHeader, password: &[u8]) -> Result<Self, StoreError> {
        Self::unlock_with(header, &PasswordKeySource::new(password)?).await
    }

    /// Creates a fresh data key and keystore header with the given key source.
    async fn create_with(source: &dyn KeySource) -> Result<(Self, KeystoreHeader), StoreError> {
        let data_key = DataKey::random();
        let header = KeystoreHeader {
            magic: *HEADER_MAGIC,
            version: STORE_VERSION,
            slots: vec![source.wrap(&data_key).await?],
        };

        Ok((Self { data_key }, header))
    }

    /// Recovers the data key from a keystore header with the given key source.
    async fn unlock_with(
        header: &KeystoreHeader,
        source: &dyn KeySource,
    ) -> Result<Self, StoreError> {
        let mut last_error: StoreError = KeystoreError::NoMatchingSlot(source.kind()).into();
        for slot in header.slots.iter().filter(|s| s.kind == source.kind()) {
            match source.unwrap(slot).await {
                Ok(data_key) => return Ok(Self { data_key }),
                Err(error) => last_error = error,
            }
        }
        Err(last_error)
    }

    /// Changes the password protecting the data key in the keystore header.
    pub async fn change_password(
        &self,
        header: &mut KeystoreHeader,
        new_password: &[u8],
    ) -> Result<(), StoreError> {
        let source = PasswordKeySource::new(new_password)?;
        let slot = source.wrap(&self.data_key).await?;

        header
            .slots
            .retain(|existing| existing.kind != PASSWORD_SLOT_KIND);
        header.slots.push(slot);
        Ok(())
    }

    pub fn storage_key(&self, key: &[u8]) -> Result<Vec<u8>, StoreError> {
        let mut out = vec![0u8; KEY_LEN];
        self.expand(STORAGE_KEY_INFO, key, &mut out)?;
        Ok(out)
    }

    fn record_key(&self, key: &[u8]) -> Result<RecordKey, StoreError> {
        let mut out = Zeroizing::new([0u8; KEY_LEN]);
        self.expand(RECORD_KEY_INFO, key, out.as_mut())?;
        Ok(RecordKey(out))
    }

    fn expand(&self, domain: &[u8], key: &[u8], out: &mut [u8]) -> Result<(), StoreError> {
        // No HKDF salt: the data key is already uniformly random.
        let hkdf = Hkdf::<Sha256>::new(None, self.data_key.expose());
        hkdf.expand_multi_info(&[domain, key], out)
            .map_err(|_| StoreError::KeyDerivation)
    }

    pub fn seal(&self, key: &[u8], value: &[u8]) -> Result<Vec<u8>, StoreError> {
        self.record_key(key)?.seal(key, value)
    }

    pub fn open(&self, key: &[u8], blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, StoreError> {
        self.record_key(key)?.open(key, blob)
    }
}

#[cfg(test)]
mod tests {
    use super::{keystore::StoredSlot, *};

    const PASSWORD: &[u8] = b"correct horse battery staple";
    const NEXT_PASSWORD: &[u8] = b"a different passphrase entirely";

    #[test]
    fn a_record_does_not_open_under_another_path() {
        let cipher = RecordCipher {
            data_key: DataKey::random(),
        };
        let blob = cipher.seal(b"first", b"secret").unwrap();

        assert!(matches!(
            cipher.open(b"second", &blob),
            Err(StoreError::Corrupt)
        ));
    }

    #[test]
    fn a_tampered_record_does_not_open() {
        let cipher = RecordCipher {
            data_key: DataKey::random(),
        };
        let mut blob = cipher.seal(b"path", b"secret").unwrap();
        *blob.last_mut().unwrap() ^= 0x01;

        assert!(matches!(
            cipher.open(b"path", &blob),
            Err(StoreError::Corrupt)
        ));
    }

    #[test]
    fn sealing_a_value_twice_gives_distinct_ciphertexts() {
        let cipher = RecordCipher {
            data_key: DataKey::random(),
        };

        assert_ne!(
            cipher.seal(b"path", b"secret").unwrap(),
            cipher.seal(b"path", b"secret").unwrap()
        );
    }

    #[tokio::test]
    async fn a_later_password_slot_is_not_shadowed() {
        let (cipher, mut header) = RecordCipher::create(PASSWORD).await.unwrap();
        let first = header.slots.remove(0);
        cipher
            .change_password(&mut header, NEXT_PASSWORD)
            .await
            .unwrap();
        header.slots.insert(0, first);

        let unlocked = RecordCipher::unlock(&header, NEXT_PASSWORD).await.unwrap();

        assert_eq!(
            unlocked.storage_key(b"probe").unwrap(),
            cipher.storage_key(b"probe").unwrap()
        );
    }

    #[tokio::test]
    async fn no_password_slot_reports_no_matching_slot() {
        let (_, mut header) = RecordCipher::create(PASSWORD).await.unwrap();
        header.slots[0].kind = "some-future-token".to_string();

        let err = RecordCipher::unlock(&header, PASSWORD).await.err().unwrap();

        assert!(matches!(
            err,
            StoreError::Keystore(KeystoreError::NoMatchingSlot(PASSWORD_SLOT_KIND))
        ));
    }

    #[tokio::test]
    async fn change_password_keeps_other_slot_kinds() {
        let (cipher, mut header) = RecordCipher::create(PASSWORD).await.unwrap();
        header.slots.insert(
            0,
            StoredSlot {
                kind: "some-future-token".to_string(),
                params: vec![],
                wrapped: vec![],
            },
        );

        cipher
            .change_password(&mut header, NEXT_PASSWORD)
            .await
            .unwrap();

        let kinds: Vec<&str> = header.slots.iter().map(|slot| slot.kind.as_str()).collect();
        assert_eq!(kinds, ["some-future-token", PASSWORD_SLOT_KIND]);
    }
}
