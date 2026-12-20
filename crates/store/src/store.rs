use serde::{Serialize, de::DeserializeOwned};
use zeroize::Zeroizing;

use crate::{
    Backend, BackendError, BackendRead, BackendWrite, Change, Changes, Key, StoreError,
    encrypted::{HEADER_KEY, KeystoreHeader, RecordCipher},
};

/// An unlocked, encrypted store.
pub struct Store {
    backend: Box<dyn Backend>,
    cipher: RecordCipher,
}

/// A read transaction on the store.
pub struct ReadTx<'a, R: ?Sized = dyn BackendRead> {
    inner: Box<R>,
    cipher: &'a RecordCipher,
}

/// A write transaction on the store.
///
/// Only one write transaction may be active at a time. Writes are buffered until
/// [`WriteTx::commit`] is called, or are discarded when the transaction is dropped.
pub struct WriteTx<'a> {
    read: ReadTx<'a, Overlay>,
}

/// Overlay of pending writes over the backend's transaction.
struct Overlay {
    inner: Box<dyn BackendWrite>,
    pending: Changes,
}

impl Store {
    /// Initializes a new store on an empty `backend`.
    pub async fn create(
        backend: impl Backend + 'static,
        password: &[u8],
    ) -> Result<Self, StoreError> {
        let (cipher, header) = RecordCipher::create(password).await?;

        let mut tx = backend.begin_write().await?;
        if tx.get(HEADER_KEY).await?.is_some() {
            return Err(StoreError::AlreadyInitialized);
        }
        tx.commit(Changes::from([(
            HEADER_KEY.to_vec(),
            Change::Put(header.encode()?),
        )]))
        .await?;

        Ok(Self {
            backend: Box::new(backend),
            cipher,
        })
    }

    /// Unlocks an existing store on `backend`.
    pub async fn unlock(
        backend: impl Backend + 'static,
        password: &[u8],
    ) -> Result<Self, StoreError> {
        let mut tx = backend.begin_read().await?;
        let header = KeystoreHeader::decode(tx.get(HEADER_KEY).await?.as_deref())?;
        drop(tx);

        Ok(Self {
            cipher: RecordCipher::unlock(&header, password).await?,
            backend: Box::new(backend),
        })
    }

    /// Changes the password protecting on this store.
    pub async fn change_password(&self, new_password: &[u8]) -> Result<(), StoreError> {
        let mut tx = self.backend.begin_write().await?;
        let mut header = KeystoreHeader::decode(tx.get(HEADER_KEY).await?.as_deref())?;
        self.cipher
            .change_password(&mut header, new_password)
            .await?;
        tx.commit(Changes::from([(
            HEADER_KEY.to_vec(),
            Change::Put(header.encode()?),
        )]))
        .await?;
        Ok(())
    }

    pub async fn begin_read(&self) -> Result<ReadTx<'_>, StoreError> {
        Ok(ReadTx {
            inner: self.backend.begin_read().await?,
            cipher: &self.cipher,
        })
    }

    /// Begins a new write transaction.
    ///
    /// Only one write transaction can exist at a time. Additional calls to `begin_write` will block until
    /// the current write transaction is committed or dropped.
    pub async fn begin_write(&self) -> Result<WriteTx<'_>, StoreError> {
        Ok(WriteTx {
            read: ReadTx {
                inner: Box::new(Overlay {
                    inner: self.backend.begin_write().await?,
                    pending: Changes::new(),
                }),
                cipher: &self.cipher,
            },
        })
    }
}

impl<R: BackendRead + ?Sized> ReadTx<'_, R> {
    pub async fn get<T: DeserializeOwned>(
        &mut self,
        key: &Key<T>,
    ) -> Result<Option<T>, StoreError> {
        let path = key.path();
        let Some(blob) = self.inner.get(&self.cipher.storage_key(&path)?).await? else {
            return Ok(None);
        };
        let plaintext = self.cipher.open(&path, &blob)?;
        Ok(Some(postcard::from_bytes(&plaintext)?))
    }
}

impl WriteTx<'_> {
    /// Like [`ReadTx::get`] but also sees this transaction's own buffered changes.
    pub async fn get<T: DeserializeOwned>(
        &mut self,
        key: &Key<T>,
    ) -> Result<Option<T>, StoreError> {
        self.read.get(key).await
    }

    /// Buffers setting `key` to `value`. Applied at commit.
    pub fn set<T: Serialize>(&mut self, key: &Key<T>, value: &T) -> Result<(), StoreError> {
        let path = key.path();
        let plaintext = Zeroizing::new(postcard::to_stdvec(value)?);
        let blob = self.read.cipher.seal(&path, &plaintext)?;
        let storage_key = self.read.cipher.storage_key(&path)?;
        self.read
            .inner
            .pending
            .insert(storage_key, Change::Put(blob));
        Ok(())
    }

    /// Buffers removal of `key`. Applied at commit.
    pub fn delete<T>(&mut self, key: &Key<T>) -> Result<(), StoreError> {
        let storage_key = self.read.cipher.storage_key(&key.path())?;
        self.read.inner.pending.insert(storage_key, Change::Delete);
        Ok(())
    }

    /// Commits all buffered changes in this transaction.
    pub async fn commit(self) -> Result<(), StoreError> {
        let Overlay { inner, pending } = *self.read.inner;
        inner.commit(pending).await?;
        Ok(())
    }
}

#[async_trait::async_trait]
impl BackendRead for Overlay {
    async fn get(&mut self, key: &[u8]) -> Result<Option<Vec<u8>>, BackendError> {
        match self.pending.get(key) {
            Some(Change::Put(value)) => Ok(Some(value.clone())),
            Some(Change::Delete) => Ok(None),
            None => self.inner.get(key).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{KeystoreError, test_backend::MemoryBackend};

    const PASSWORD: &[u8] = b"correct horse battery staple";
    const NEXT_PASSWORD: &[u8] = b"a different passphrase entirely";
    const GREETING: Key<String> = Key::new("greeting");

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack
            .windows(needle.len())
            .any(|window| window == needle)
    }

    #[tokio::test]
    async fn records_round_trip() {
        let store = Store::create(MemoryBackend::default(), PASSWORD)
            .await
            .unwrap();

        let mut tx = store.begin_write().await.unwrap();
        tx.set(&GREETING, &"hello".to_string()).unwrap();
        tx.commit().await.unwrap();

        let mut tx = store.begin_read().await.unwrap();
        assert_eq!(tx.get(&GREETING).await.unwrap().unwrap(), "hello");
        drop(tx);

        let mut tx = store.begin_write().await.unwrap();
        tx.delete(&GREETING).unwrap();
        tx.commit().await.unwrap();

        let mut tx = store.begin_read().await.unwrap();
        assert!(tx.get(&GREETING).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_dropped_write_writes_nothing() {
        let store = Store::create(MemoryBackend::default(), PASSWORD)
            .await
            .unwrap();

        let mut tx = store.begin_write().await.unwrap();
        tx.set(&GREETING, &"hello".to_string()).unwrap();
        drop(tx);

        let mut tx = store.begin_read().await.unwrap();
        assert!(tx.get(&GREETING).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_write_reads_its_own_saves_and_deletes() {
        let store = Store::create(MemoryBackend::default(), PASSWORD)
            .await
            .unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.set(&GREETING, &"committed".to_string()).unwrap();
        tx.commit().await.unwrap();

        let mut tx = store.begin_write().await.unwrap();
        tx.set(&GREETING, &"pending".to_string()).unwrap();
        assert_eq!(tx.get(&GREETING).await.unwrap().unwrap(), "pending");

        tx.delete(&GREETING).unwrap();
        assert!(tx.get(&GREETING).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn backend_does_not_store_plaintext_or_logical_keys() {
        let backend = MemoryBackend::default();
        let store = Store::create(backend.clone(), PASSWORD).await.unwrap();
        let id = [7u8; 16];

        let mut tx = store.begin_write().await.unwrap();
        tx.set(&Key::new("vault").with(id), &"secret".to_string())
            .unwrap();
        tx.commit().await.unwrap();

        for (key, value) in backend.entries() {
            if key == HEADER_KEY {
                continue;
            }
            assert!(!contains(&key, b"vault"));
            assert!(!contains(&key, &id));
            assert!(!contains(&value, b"secret"));
        }
    }

    #[tokio::test]
    async fn wrong_password_is_rejected() {
        let backend = MemoryBackend::default();
        Store::create(backend.clone(), PASSWORD).await.unwrap();

        let err = Store::unlock(backend, b"wrong password")
            .await
            .err()
            .unwrap();
        assert!(matches!(
            err,
            StoreError::Keystore(KeystoreError::InvalidPassword)
        ));
    }

    #[tokio::test]
    async fn unlock_requires_an_initialized_store() {
        let err = Store::unlock(MemoryBackend::default(), PASSWORD)
            .await
            .err()
            .unwrap();
        assert!(matches!(err, StoreError::NotInitialized));
    }

    #[tokio::test]
    async fn create_refuses_an_existing_store() {
        let backend = MemoryBackend::default();
        Store::create(backend.clone(), PASSWORD).await.unwrap();

        let err = Store::create(backend, b"another password")
            .await
            .err()
            .unwrap();
        assert!(matches!(err, StoreError::AlreadyInitialized));
    }

    #[tokio::test]
    async fn create_rejects_an_empty_password() {
        let err = Store::create(MemoryBackend::default(), b"")
            .await
            .err()
            .unwrap();
        assert!(matches!(
            err,
            StoreError::Keystore(KeystoreError::EmptyPassword)
        ));
    }

    #[tokio::test]
    async fn change_password_replaces_the_password() {
        let backend = MemoryBackend::default();
        let store = Store::create(backend.clone(), PASSWORD).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.set(&GREETING, &"secret".to_string()).unwrap();
        tx.commit().await.unwrap();

        store.change_password(NEXT_PASSWORD).await.unwrap();
        drop(store);

        let err = Store::unlock(backend.clone(), PASSWORD)
            .await
            .err()
            .unwrap();
        assert!(matches!(
            err,
            StoreError::Keystore(KeystoreError::InvalidPassword)
        ));
        let store = Store::unlock(backend, NEXT_PASSWORD).await.unwrap();
        let mut tx = store.begin_read().await.unwrap();
        assert_eq!(tx.get(&GREETING).await.unwrap().unwrap(), "secret");
    }
}
