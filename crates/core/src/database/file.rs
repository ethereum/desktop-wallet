use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

use alloy_primitives::hex;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{BatchOp, Database, DatabaseError};

// The store's own files. Record files are named by hex digests, so these can't collide.
const WRITER_LOCK: &str = ".writer-lock";
const JOURNAL: &str = ".batch-journal";
const JOURNAL_TMP: &str = ".batch-journal.tmp";

const JOURNAL_MAGIC: &[u8; 8] = b"EDWJRNL1";
const JOURNAL_PUT: u8 = 0;
const JOURNAL_DELETE: u8 = 1;

/// Directory-backed [`Database`] with one file per record.
///
/// On Unix the directory is `0700` and each record `0600`. This is not encryption: wrap it
/// in [`super::encrypted::EncryptedDatabase`] before storing anything sensitive.
///
/// A batch of more than one write is journaled before it is applied. If a process stops
/// partway, the next [`FileDatabase::open`] or write, from any process, finishes the batch.
pub struct FileDatabase {
    dir: PathBuf,
}

/// A write addressed by record file. `None` deletes the record.
struct RecordWrite {
    digest: [u8; 32],
    value: Option<Zeroizing<Vec<u8>>>,
}

#[derive(Debug, thiserror::Error)]
pub enum FileDatabaseError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl FileDatabase {
    /// Opens the store rooted at `dir`, creating it if needed. An existing directory has its
    /// permissions tightened rather than being rejected.
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, FileDatabaseError> {
        let dir = dir.as_ref().to_path_buf();
        create_private_dir(&dir)?;
        let _writer = lock_writers(&dir)?;
        finish_pending_batch(&dir)?;
        Ok(Self { dir })
    }

    /// Hash of the key as a filename. Not confidentiality: blinding happens in
    /// [`super::encrypted::EncryptedDatabase`].
    fn key_path(&self, key: &[u8]) -> PathBuf {
        record_path(&self.dir, &record_digest(key))
    }
}

//? Reads run inline on the caller's task. Records are small, but a high-traffic backend
//? should move them off the async executor as well.
#[async_trait::async_trait]
impl Database for FileDatabase {
    async fn lock(&self) -> Result<super::DatabaseGuard, DatabaseError> {
        let path = self.dir.join(".operation-lock");
        tokio::task::spawn_blocking(move || {
            let file = create_private_file(&path)?;
            file.lock()?;
            Ok(Box::new(file) as super::DatabaseGuard)
        })
        .await
        .map_err(|error| DatabaseError::Other(Box::new(error)))?
        .map_err(|error: std::io::Error| FileDatabaseError::Io(error).into())
    }

    async fn get(&self, key: &[u8]) -> Result<Option<Zeroizing<Vec<u8>>>, DatabaseError> {
        match std::fs::read(self.key_path(key)) {
            Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(FileDatabaseError::Io(e).into()),
        }
    }

    async fn batch(&self, ops: Vec<BatchOp>) -> Result<(), DatabaseError> {
        let writes: Vec<RecordWrite> = ops.into_iter().map(RecordWrite::from).collect();
        let dir = self.dir.clone();
        tokio::task::spawn_blocking(move || write_records(&dir, &writes))
            .await
            .map_err(|error| DatabaseError::Other(Box::new(error)))?
            .map_err(|error| FileDatabaseError::Io(error).into())
    }
}

impl From<FileDatabaseError> for DatabaseError {
    fn from(err: FileDatabaseError) -> Self {
        DatabaseError::Other(Box::new(err))
    }
}

impl From<BatchOp> for RecordWrite {
    fn from(op: BatchOp) -> Self {
        match op {
            BatchOp::Put { key, value } => Self {
                digest: record_digest(&key),
                value: Some(value),
            },
            BatchOp::Delete { key } => Self {
                digest: record_digest(&key),
                value: None,
            },
        }
    }
}

fn record_digest(key: &[u8]) -> [u8; 32] {
    Sha256::digest(key).into()
}

fn record_path(dir: &Path, digest: &[u8; 32]) -> PathBuf {
    dir.join(hex::encode(digest))
}

/// Serializes writers across processes. This is a separate file from `.operation-lock`,
/// which a caller may already hold around the write.
fn lock_writers(dir: &Path) -> Result<std::fs::File, std::io::Error> {
    let file = create_private_file(&dir.join(WRITER_LOCK))?;
    file.lock()?;
    Ok(file)
}

/// Applies `writes` as one atomic write. A pending batch is finished first, so its writes
/// can never land after these.
fn write_records(dir: &Path, writes: &[RecordWrite]) -> Result<(), std::io::Error> {
    let _writer = lock_writers(dir)?;
    finish_pending_batch(dir)?;
    match writes {
        [] => Ok(()),
        [write] => {
            apply_record(dir, write)?;
            sync_dir(dir)
        }
        _ => {
            commit_journal(dir, writes)?;
            apply_journal(dir, writes)
        }
    }
}

/// Discards a journal that was never committed and finishes one that was.
fn finish_pending_batch(dir: &Path) -> Result<(), std::io::Error> {
    remove_if_present(&dir.join(JOURNAL_TMP))?;
    let journal = match std::fs::read(dir.join(JOURNAL)) {
        Ok(bytes) => Zeroizing::new(bytes),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    apply_journal(dir, &decode_journal(&journal)?)
}

/// Writes the journal and publishes it with a rename, which commits the batch.
fn commit_journal(dir: &Path, writes: &[RecordWrite]) -> Result<(), std::io::Error> {
    let tmp = dir.join(JOURNAL_TMP);
    let commit = || -> Result<(), std::io::Error> {
        let file = create_private_file(&tmp)?;
        std::io::Write::write_all(&mut &file, &encode_journal(writes))?;
        file.sync_all()?;
        std::fs::rename(&tmp, dir.join(JOURNAL))?;
        sync_dir(dir)
    };
    commit().inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Applies a committed journal's writes and then removes it. Applying it again is harmless.
fn apply_journal(dir: &Path, writes: &[RecordWrite]) -> Result<(), std::io::Error> {
    for write in writes {
        apply_record(dir, write)?;
    }
    sync_dir(dir)?;
    remove_if_present(&dir.join(JOURNAL))?;
    sync_dir(dir)
}

/// Writes or deletes one record file. The caller syncs the directory afterwards.
fn apply_record(dir: &Path, write: &RecordWrite) -> Result<(), std::io::Error> {
    let path = record_path(dir, &write.digest);
    let Some(value) = &write.value else {
        return remove_if_present(&path);
    };
    let tmp = path.with_extension("tmp");

    // Flush before rename so a published file is complete; set the mode at creation so
    // the record is never briefly world-readable.
    let put = || -> Result<(), std::io::Error> {
        let file = create_private_file(&tmp)?;
        std::io::Write::write_all(&mut &file, value)?;
        file.sync_all()?;
        std::fs::rename(&tmp, &path)
    };
    put().inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn remove_if_present(path: &Path) -> Result<(), std::io::Error> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// `EDWJRNL1`, then for each write a tag byte and the record digest. A put follows them
/// with the value's length as a little-endian `u64` and the value itself.
fn encode_journal(writes: &[RecordWrite]) -> Zeroizing<Vec<u8>> {
    let len = JOURNAL_MAGIC.len()
        + writes
            .iter()
            .map(|write| 1 + 32 + write.value.as_ref().map_or(0, |value| 8 + value.len()))
            .sum::<usize>();
    let mut bytes = Zeroizing::new(Vec::with_capacity(len));
    bytes.extend_from_slice(JOURNAL_MAGIC);
    for write in writes {
        if let Some(value) = &write.value {
            bytes.push(JOURNAL_PUT);
            bytes.extend_from_slice(&write.digest);
            bytes.extend_from_slice(&(value.len() as u64).to_le_bytes());
            bytes.extend_from_slice(value);
        } else {
            bytes.push(JOURNAL_DELETE);
            bytes.extend_from_slice(&write.digest);
        }
    }
    bytes
}

fn decode_journal(bytes: &[u8]) -> Result<Vec<RecordWrite>, std::io::Error> {
    let corrupt = || std::io::Error::new(ErrorKind::InvalidData, "corrupt batch journal");
    let mut rest = bytes
        .strip_prefix(JOURNAL_MAGIC.as_slice())
        .ok_or_else(corrupt)?;
    let mut writes = Vec::new();
    while let Some((&tag, tail)) = rest.split_first() {
        let (digest, tail) = tail.split_first_chunk::<32>().ok_or_else(corrupt)?;
        let (value, tail) = match tag {
            JOURNAL_PUT => {
                let (len, tail) = tail.split_first_chunk::<8>().ok_or_else(corrupt)?;
                let len = usize::try_from(u64::from_le_bytes(*len)).map_err(|_| corrupt())?;
                let (value, tail) = tail.split_at_checked(len).ok_or_else(corrupt)?;
                (Some(Zeroizing::new(value.to_vec())), tail)
            }
            JOURNAL_DELETE => (None, tail),
            _ => return Err(corrupt()),
        };
        writes.push(RecordWrite {
            digest: *digest,
            value,
        });
        rest = tail;
    }
    Ok(writes)
}

#[cfg(unix)]
fn sync_dir(dir: &Path) -> Result<(), std::io::Error> {
    std::fs::File::open(dir)?.sync_all()
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> Result<(), std::io::Error> {
    Ok(())
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> Result<(), std::io::Error> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    if !dir.exists() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        return Ok(());
    }

    let mut perms = std::fs::metadata(dir)?.permissions();
    if perms.mode() & 0o077 != 0 {
        perms.set_mode(0o700);
        std::fs::set_permissions(dir, perms)?;
    }
    Ok(())
}

#[cfg(unix)]
fn create_private_file(path: &Path) -> Result<std::fs::File, std::io::Error> {
    use std::os::unix::fs::OpenOptionsExt;

    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

//? Windows ACLs are not a mode bitmask, so there is no equivalent one-line tightening. A
//? Windows target needs its own handling before it stores anything sensitive.
#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> Result<(), std::io::Error> {
    std::fs::create_dir_all(dir)
}

#[cfg(not(unix))]
fn create_private_file(path: &Path) -> Result<std::fs::File, std::io::Error> {
    std::fs::File::create(path)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::test_support::TempDir;

    fn record_files(dir: &Path) -> Vec<PathBuf> {
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        paths.sort();
        paths
    }

    #[tokio::test]
    async fn rewriting_one_key_does_not_change_other_files() {
        let dir = TempDir::new();
        let db = FileDatabase::open(dir.path()).unwrap();
        db.put(b"first", b"one").await.unwrap();
        db.put(b"second", b"two").await.unwrap();

        let before: Vec<_> = record_files(dir.path())
            .iter()
            .map(|p| std::fs::read(p).unwrap())
            .collect();
        db.put(b"first", b"one again").await.unwrap();
        let after: Vec<_> = record_files(dir.path())
            .iter()
            .map(|p| std::fs::read(p).unwrap())
            .collect();

        let changed = before.iter().filter(|bytes| !after.contains(bytes)).count();
        assert_eq!(changed, 1);
    }

    fn record(key: &[u8], value: &[u8]) -> RecordWrite {
        RecordWrite::from(BatchOp::put(key, value))
    }

    #[tokio::test]
    async fn batch_applies_operations_in_order() {
        let dir = TempDir::new();
        let db = FileDatabase::open(dir.path()).unwrap();
        db.put(b"stale", b"old").await.unwrap();

        db.batch(vec![
            BatchOp::put(b"first", b"one"),
            BatchOp::delete(b"stale"),
            BatchOp::put(b"first", b"two"),
        ])
        .await
        .unwrap();

        assert_eq!(&*db.get(b"first").await.unwrap().unwrap(), b"two");
        assert!(db.get(b"stale").await.unwrap().is_none());
        assert!(!dir.path().join(JOURNAL).exists());
    }

    #[tokio::test]
    async fn committed_batch_is_finished_on_open() {
        let dir = TempDir::new();
        FileDatabase::open(dir.path()).unwrap();
        // A process that stops after committing leaves the journal behind.
        commit_journal(
            dir.path(),
            &[record(b"first", b"one"), record(b"second", b"two")],
        )
        .unwrap();

        let db = FileDatabase::open(dir.path()).unwrap();

        assert_eq!(&*db.get(b"first").await.unwrap().unwrap(), b"one");
        assert_eq!(&*db.get(b"second").await.unwrap().unwrap(), b"two");
        assert!(!dir.path().join(JOURNAL).exists());
    }

    #[tokio::test]
    async fn uncommitted_batch_is_discarded_on_open() {
        let dir = TempDir::new();
        FileDatabase::open(dir.path()).unwrap();
        // A process that stops before the rename leaves only the temporary journal.
        let journal = encode_journal(&[record(b"first", b"one"), record(b"second", b"two")]);
        std::fs::write(dir.path().join(JOURNAL_TMP), &*journal).unwrap();

        let db = FileDatabase::open(dir.path()).unwrap();

        assert!(db.get(b"first").await.unwrap().is_none());
        assert!(db.get(b"second").await.unwrap().is_none());
        assert!(!dir.path().join(JOURNAL_TMP).exists());
    }

    #[tokio::test]
    async fn pending_batch_is_finished_before_a_later_write() {
        let dir = TempDir::new();
        let db = FileDatabase::open(dir.path()).unwrap();
        commit_journal(
            dir.path(),
            &[record(b"key", b"old"), record(b"other", b"one")],
        )
        .unwrap();

        db.put(b"key", b"new").await.unwrap();

        assert_eq!(&*db.get(b"key").await.unwrap().unwrap(), b"new");
        assert_eq!(&*db.get(b"other").await.unwrap().unwrap(), b"one");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn new_store_is_not_world_readable() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        let db = FileDatabase::open(dir.path()).unwrap();
        db.put(b"pk", b"secret").await.unwrap();

        let dir_mode = std::fs::metadata(dir.path()).unwrap().permissions().mode();
        assert_eq!(dir_mode & 0o777, 0o700);

        for record in record_files(dir.path()) {
            let mode = std::fs::metadata(&record).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{record:?}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn existing_permissive_directory_is_tightened() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        std::fs::create_dir_all(dir.path()).unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();

        FileDatabase::open(dir.path()).unwrap();

        let mode = std::fs::metadata(dir.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
