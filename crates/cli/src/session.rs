use std::{
    ffi::OsString,
    fs, io,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use edw_core::{
    fs::create_private_dir,
    instance::{DataDir, Instance, InstanceError},
};
use edw_primitives::NetworkId;
use edw_store::{KeystoreError, StoreError};
use zeroize::Zeroizing;

const TTL: Duration = Duration::from_mins(15);

const RECORD: &str = "session";

const NO_RUNTIME_DIR: &str = "XDG_RUNTIME_DIR is not set, so no session can be held";

/// The unlocked network and its password, kept between commands for [`TTL`] after last use.
pub struct Session {
    pub data_dir: PathBuf,
    pub network: NetworkId,
    pub password: Zeroizing<String>,
}

/// The session store under [`runtime_dir`]: `None` without one, or why it cannot be opened.
pub struct SessionFile(Option<Result<PathBuf, String>>);

impl SessionFile {
    pub fn runtime() -> Self {
        let Some(dir) = runtime_dir(std::env::var_os("XDG_RUNTIME_DIR")) else {
            return Self(None);
        };
        Self(Some(
            create_private_dir(&dir)
                .map(|()| dir.join(RECORD))
                .map_err(|error| {
                    format!(
                        "the session store at {} cannot be opened: {error}",
                        dir.display()
                    )
                }),
        ))
    }

    /// A store with no runtime directory, as where `XDG_RUNTIME_DIR` is unset.
    #[cfg(test)]
    pub const fn unavailable() -> Self {
        Self(None)
    }

    fn opened(&self) -> Result<Option<&Path>, anyhow::Error> {
        match &self.0 {
            None => Ok(None),
            Some(Ok(path)) => Ok(Some(path)),
            Some(Err(reason)) => Err(anyhow::anyhow!("{reason}")),
        }
    }

    /// The live session, renewed for another [`TTL`]. An expired one is removed.
    pub fn load(&self) -> Option<Session> {
        let path = self.opened().ok()??;
        let raw = read_record(path).ok()??;
        let mut parts = std::str::from_utf8(&raw).ok()?.splitn(4, '\n');
        let deadline = UNIX_EPOCH.checked_add(Duration::from_secs(parts.next()?.parse().ok()?))?;
        let data_dir = parts.next()?;
        let network = parts.next()?;
        let password = parts.next()?;

        if SystemTime::now() >= deadline {
            let _ = remove_record(path);
            return None;
        }

        let session = Session {
            data_dir: PathBuf::from(data_dir),
            network: network.parse().ok()?,
            password: Zeroizing::new(password.to_string()),
        };
        let _ = self.store(&session);
        Some(session)
    }

    /// The live session whose wallet instance is still in its data directory.
    ///
    /// A session for an instance that has been removed is deleted, so the wallet is locked.
    pub fn load_if_present(&self) -> Option<Session> {
        let session = self.load()?;
        if DataDir::new(&session.data_dir).has_instance(session.network) {
            return Some(session);
        }
        let _ = self.clear();
        None
    }

    /// Opens `session`'s instance. A session whose password no longer opens it is removed, and
    /// `None` returned, so the wallet counts as locked.
    pub async fn open(&self, session: &Session) -> Result<Option<Instance>, anyhow::Error> {
        let data_dir = DataDir::new(&session.data_dir);
        match Instance::open(&data_dir, session.network, session.password.as_bytes()).await {
            Ok(instance) => Ok(Some(instance)),
            Err(InstanceError::Unlock(StoreError::Keystore(KeystoreError::InvalidPassword))) => {
                self.clear()?;
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Fails when there is a session store but its record cannot be read, which [`Self::load`]
    /// reports as no session.
    pub fn check_readable(&self) -> Result<(), anyhow::Error> {
        if let Some(path) = self.opened()? {
            read_record(path)
                .map_err(|error| anyhow::anyhow!("the session store cannot be read: {error}"))?;
        }
        Ok(())
    }

    pub fn store(&self, session: &Session) -> Result<(), anyhow::Error> {
        let path = self.opened()?.context(NO_RUNTIME_DIR)?;
        let deadline = SystemTime::now()
            .checked_add(TTL)
            .and_then(|deadline| deadline.duration_since(UNIX_EPOCH).ok())
            .context("the system clock is out of range")?
            .as_secs();
        let record = Zeroizing::new(format!(
            "{deadline}\n{}\n{}\n{}",
            session.data_dir.display(),
            session.network,
            session.password.as_str()
        ));
        write_record(path, record.as_bytes())?;
        Ok(())
    }

    /// Whether there was a session to remove.
    pub fn clear(&self) -> Result<bool, anyhow::Error> {
        let Some(path) = self.opened()? else {
            return Ok(false);
        };
        let existed = read_record(path)?.is_some();
        remove_record(path)?;
        Ok(existed)
    }
}

/// Whether this system has a place for a session, even one that cannot be opened.
pub fn can_hold() -> bool {
    runtime_dir(std::env::var_os("XDG_RUNTIME_DIR")).is_some()
}

fn runtime_dir(xdg_runtime_dir: Option<OsString>) -> Option<PathBuf> {
    xdg_runtime_dir
        .filter(|dir| !dir.is_empty())
        .map(|dir| PathBuf::from(dir).join("edw"))
}

fn read_record(path: &Path) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn write_record(path: &Path, value: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let write = || -> io::Result<()> {
        let file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        io::Write::write_all(&mut &file, value)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

fn remove_record(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}
#[cfg(test)]
mod tests {
    use std::{
        os::unix::fs::PermissionsExt,
        sync::atomic::{AtomicU64, Ordering},
    };

    use super::*;

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn isolated() -> (SessionFile, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "edw-session-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        create_private_dir(&dir).unwrap();
        (SessionFile(Some(Ok(dir.join(RECORD)))), dir)
    }

    fn sample(network: NetworkId) -> Session {
        Session {
            data_dir: PathBuf::from("/tmp/edw-data"),
            network,
            password: Zeroizing::new("secret".into()),
        }
    }

    #[test]
    fn load_returns_what_was_stored() {
        let (sessions, dir) = isolated();
        sessions.store(&sample(NetworkId(11_155_111))).unwrap();
        let loaded = sessions.load().unwrap();
        assert_eq!(loaded.network, NetworkId(11_155_111));
        assert_eq!(loaded.password.as_str(), "secret");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn store_replaces_the_unlocked_network() {
        let (sessions, dir) = isolated();
        sessions.store(&sample(NetworkId(11_155_111))).unwrap();
        sessions.store(&sample(NetworkId(1337))).unwrap();
        assert_eq!(sessions.load().unwrap().network, NetworkId(1337));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn runtime_dir_is_under_xdg_runtime_dir() {
        assert_eq!(
            runtime_dir(Some("/run/user/501".into())),
            Some(PathBuf::from("/run/user/501/edw"))
        );
    }

    #[test]
    fn runtime_dir_is_none_without_xdg_runtime_dir() {
        assert_eq!(runtime_dir(None), None);
    }

    #[test]
    fn runtime_dir_treats_an_empty_variable_as_unset() {
        assert_eq!(runtime_dir(Some("".into())), None);
    }

    #[test]
    fn clear_reports_a_store_that_cannot_be_opened() {
        let sessions = SessionFile(Some(Err("the session store cannot be opened".into())));
        assert!(sessions.clear().is_err());
    }

    #[tokio::test]
    async fn open_removes_a_session_whose_password_no_longer_opens_its_instance() {
        let (sessions, dir) = isolated();
        let data_dir = DataDir::new(&dir.join("data"));
        Instance::open_or_create(&data_dir, NetworkId(31_337), b"current")
            .await
            .unwrap();
        let stale = Session {
            data_dir: data_dir.path().to_path_buf(),
            network: NetworkId(31_337),
            password: Zeroizing::new("previous".into()),
        };
        sessions.store(&stale).unwrap();
        assert!(sessions.open(&stale).await.unwrap().is_none());
        assert!(sessions.load().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn check_readable_reports_a_record_that_cannot_be_read() {
        let (sessions, dir) = isolated();
        sessions.store(&sample(NetworkId(1))).unwrap();
        let record = std::fs::read_dir(&dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        std::fs::remove_file(&record).unwrap();
        std::fs::create_dir(&record).unwrap();

        assert!(sessions.check_readable().is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn clear_reports_whether_a_session_existed() {
        let (sessions, dir) = isolated();
        sessions.store(&sample(NetworkId(1))).unwrap();
        assert!(sessions.clear().unwrap());
        assert!(!sessions.clear().unwrap());
        assert!(sessions.load().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_session_for_a_removed_instance_is_dropped() {
        let (sessions, runtime) = isolated();
        sessions.store(&sample(NetworkId(1))).unwrap();

        assert!(sessions.load_if_present().is_none());
        assert!(sessions.load().is_none());
        let _ = std::fs::remove_dir_all(runtime);
    }

    #[test]
    fn a_stored_session_is_readable_only_by_its_owner() {
        let (sessions, dir) = isolated();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        create_private_dir(&dir).unwrap();
        sessions.store(&sample(NetworkId(1))).unwrap();

        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(RECORD)), 0o600);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_session_for_an_existing_instance_is_kept() {
        let (sessions, runtime) = isolated();
        let data = std::env::temp_dir().join(format!(
            "edw-data-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let instance = data.join("mainnet");
        std::fs::create_dir_all(&instance).unwrap();
        std::fs::write(instance.join("record"), b"x").unwrap();
        let session = Session {
            data_dir: DataDir::new(&data).path().to_path_buf(),
            network: NetworkId(1),
            password: Zeroizing::new("secret".into()),
        };
        sessions.store(&session).unwrap();

        let loaded = sessions.load_if_present().unwrap();
        assert_eq!(loaded.network, NetworkId(1));
        assert_eq!(loaded.password.as_str(), "secret");
        let _ = std::fs::remove_dir_all(runtime);
        let _ = std::fs::remove_dir_all(data);
    }
}
