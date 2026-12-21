use std::{path::Path, sync::Arc};

use edw_store::{Backend, BackendError, BackendRead, BackendWrite, Change, Changes};
use redb::{
    Database, ReadTransaction, ReadableDatabase, ReadableTable, TableDefinition, WriteTransaction,
    backends::InMemoryBackend,
};
use tokio::task::spawn_blocking;

const TABLE: TableDefinition<&[u8], &[u8]> = TableDefinition::new("kv");

/// Database backend using redb.
///
/// <https://docs.rs/redb/latest/redb/>
pub struct RedbBackend {
    db: Arc<Database>,
}

pub struct ReadTx {
    tx: ReadTransaction,
}

pub struct WriteTx {
    tx: WriteTransaction,
}

impl RedbBackend {
    /// Opens a new redb database at the specified path.
    ///
    /// - If the database file does not exist, it will be created.
    /// - If a file already exists at the specified path, it will be opened.
    ///
    /// Returns an error if the database cannot be created or opened.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, BackendError> {
        let db = Database::create(path).map_err(BackendError::new)?;
        let db = Arc::new(db);
        Ok(Self { db })
    }

    /// Creates a new in-memory redb database.
    #[must_use]
    pub fn in_memory() -> Self {
        #[expect(
            clippy::expect_used,
            reason = "In-memory database creation is infallible"
        )]
        #[expect(clippy::missing_panics_doc)]
        let db = Database::builder()
            .create_with_backend(InMemoryBackend::new())
            .expect("In-memory database creation failed");
        let db = Arc::new(db);

        Self { db }
    }
}

#[async_trait::async_trait]
impl Backend for RedbBackend {
    async fn begin_read(&self) -> Result<Box<dyn BackendRead>, BackendError> {
        let tx = self.db.begin_read().map_err(BackendError::new)?;
        Ok(Box::new(ReadTx { tx }))
    }

    async fn begin_write(&self) -> Result<Box<dyn BackendWrite>, BackendError> {
        let db = self.db.clone();
        let tx = spawn_blocking(move || db.begin_write())
            .await
            .map_err(BackendError::new)?
            .map_err(BackendError::new)?;

        Ok(Box::new(WriteTx { tx }))
    }
}

#[async_trait::async_trait]
impl BackendRead for ReadTx {
    async fn get(&mut self, key: &[u8]) -> Result<Option<Vec<u8>>, BackendError> {
        let table = match self.tx.open_table(TABLE) {
            Ok(t) => t,
            Err(redb::TableError::TableDoesNotExist(_)) => {
                return Ok(None);
            }
            Err(e) => return Err(BackendError::new(e)),
        };

        if let Some(v) = table.get(key).map_err(BackendError::new)? {
            Ok(Some(v.value().to_vec()))
        } else {
            Ok(None)
        }
    }
}

#[async_trait::async_trait]
impl BackendRead for WriteTx {
    async fn get(&mut self, key: &[u8]) -> Result<Option<Vec<u8>>, BackendError> {
        let table = match self.tx.open_table(TABLE) {
            Ok(t) => t,
            Err(redb::TableError::TableDoesNotExist(_)) => {
                return Ok(None);
            }
            Err(e) => return Err(BackendError::new(e)),
        };

        if let Some(v) = table.get(key).map_err(BackendError::new)? {
            Ok(Some(v.value().to_vec()))
        } else {
            Ok(None)
        }
    }
}

#[async_trait::async_trait]
impl BackendWrite for WriteTx {
    async fn commit(mut self: Box<Self>, changes: Changes) -> Result<(), BackendError> {
        let mut table = self.tx.open_table(TABLE).map_err(BackendError::new)?;
        for (k, v) in changes {
            match v {
                Change::Put(value) => table
                    .insert(k.as_slice(), value.as_slice())
                    .map_err(BackendError::new)?,
                Change::Delete => table.remove(k.as_slice()).map_err(BackendError::new)?,
            };
        }
        drop(table);

        self.tx.commit().map_err(BackendError::new)
    }
}
