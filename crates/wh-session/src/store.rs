//! Encrypted session file (XChaCha20-Poly1305, key in the keychain or, without one, in
//! `session.key`) plus a lock file, so several server processes share one session (spec §6.2).
//! Format: `WHS1` | 24-byte nonce | ciphertext.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chacha20poly1305::aead::{Aead, Generate, Key, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use wh_auth::TokenSet;

use crate::error::SessionError;

const MAGIC: &[u8; 4] = b"WHS1";
const NONCE_LEN: usize = 24;

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionData {
    /// cookie_store JSON (see `wh_http::jar_to_json`).
    pub cookies: String,
    pub mijn_token: Option<TokenSet>,
    pub logged_in_at: Option<u64>,
}

impl std::fmt::Debug for SessionData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionData")
            .field(
                "cookies",
                &format_args!("\"<redacted {} bytes>\"", self.cookies.len()),
            )
            .field("mijn_token", &self.mijn_token)
            .field("logged_in_at", &self.logged_in_at)
            .finish()
    }
}

pub struct SessionFile {
    path: PathBuf,
    lock_path: PathBuf,
}

/// Holds the exclusive lock until dropped.
pub struct LockGuard {
    _file: File,
}

impl SessionFile {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join("session.bin"),
            lock_path: dir.join("session.lock"),
        }
    }

    pub fn exists(&self) -> bool {
        self.path.exists()
    }

    pub fn load(&self, key: &[u8; 32]) -> Result<SessionData, SessionError> {
        let bytes = match std::fs::read(&self.path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(SessionData::default()),
            Err(e) => return Err(e.into()),
        };
        let plain = decrypt(key, &bytes)?;
        serde_json::from_slice(&plain).map_err(|_| SessionError::Corrupt)
    }

    pub fn save(&self, key: &[u8; 32], data: &SessionData) -> Result<(), SessionError> {
        if let Some(dir) = self.path.parent() {
            create_private_dir(dir)?;
        }
        let plain = serde_json::to_vec(data).map_err(|_| SessionError::Corrupt)?;
        let tmp = self.path.with_extension("tmp");
        write_private(&tmp, &encrypt(key, &plain)?)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    pub fn remove(&self) -> Result<(), SessionError> {
        self.remove_existing().map(|_| ())
    }

    /// Remove the file; `true` when there was one.
    pub fn remove_existing(&self) -> Result<bool, SessionError> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Take the lock if it is free right now (used where we cannot await, such as `Drop`).
    pub(crate) fn try_lock_now(&self) -> Result<Option<LockGuard>, SessionError> {
        let file = open_lock_file(&self.lock_path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(LockGuard { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }

    /// Exclusive lock across processes; polls every 50 ms until `wait` has passed.
    pub async fn lock(&self, wait: Duration) -> Result<LockGuard, SessionError> {
        let file = open_lock_file(&self.lock_path)?;
        let deadline = Instant::now() + wait;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(LockGuard { _file: file }),
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(SessionError::LockTimeout(
                        self.lock_path.display().to_string(),
                    ));
                }
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
        }
    }
}

/// Open (creating it, and its private directory) the lock file at `path`.
fn open_lock_file(path: &Path) -> Result<File, SessionError> {
    if let Some(dir) = path.parent() {
        create_private_dir(dir)?;
    }
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?)
}

/// `login.lock` in the state dir: held for the whole interactive login, so only one login (one
/// 2FA push) runs at a time across processes, while the session lock stays free. Everything
/// else fails fast with [`SessionError::LoginInProgress`] while it is held.
pub struct LoginLock {
    path: PathBuf,
}

impl LoginLock {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join("login.lock"),
        }
    }

    /// Shared (a check) or exclusive (a login) lock, without waiting.
    fn try_lock(&self, shared: bool) -> Result<Option<LockGuard>, SessionError> {
        let file = open_lock_file(&self.path)?;
        let locked = if shared {
            file.try_lock_shared()
        } else {
            file.try_lock()
        };
        match locked {
            Ok(()) => Ok(Some(LockGuard { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }

    /// Take the lock for a login. Waits at most `wait` (a [`check`](Self::check) holds it for an
    /// instant), then `LoginInProgress`.
    pub async fn acquire(&self, wait: Duration) -> Result<LockGuard, SessionError> {
        let deadline = Instant::now() + wait;
        loop {
            if let Some(guard) = self.try_lock(false)? {
                return Ok(guard);
            }
            if Instant::now() >= deadline {
                return Err(SessionError::LoginInProgress);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// `LoginInProgress` while a login holds the lock; otherwise `Ok` (the lock is released
    /// again at once). Takes the lock shared, so ordinary calls never trip each other.
    pub fn check(&self) -> Result<(), SessionError> {
        match self.try_lock(true)? {
            Some(_guard) => Ok(()),
            None => Err(SessionError::LoginInProgress),
        }
    }
}

/// The session key on systems without a usable keychain: 32 random bytes in `session.key` in
/// the state dir, owner-only (0600 on unix).
pub struct KeyFile {
    path: PathBuf,
}

impl KeyFile {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join("session.key"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Read the key, or create it atomically: written in full to a temp file first, then linked
    /// into place, so a concurrent reader never sees a partial key and an existing key is never
    /// replaced.
    pub fn load_or_create(&self) -> Result<[u8; 32], SessionError> {
        if let Some(key) = self.read()? {
            return Ok(key);
        }
        if let Some(dir) = self.path.parent() {
            create_private_dir(dir)?;
        }
        let mut key = [0u8; 32];
        rand::fill(&mut key);
        let tmp = self
            .path
            .with_extension(format!("key.{}.tmp", std::process::id()));
        write_private(&tmp, &key)?;
        let linked = std::fs::hard_link(&tmp, &self.path);
        let _ = std::fs::remove_file(&tmp);
        match linked {
            Ok(()) => Ok(key),
            // another process won the race: use its key
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                self.read()?.ok_or(SessionError::Corrupt)
            }
            Err(e) => Err(e.into()),
        }
    }

    fn read(&self) -> Result<Option<[u8; 32]>, SessionError> {
        match std::fs::read(&self.path) {
            Ok(bytes) => bytes
                .try_into()
                .map(Some)
                .map_err(|_| SessionError::Corrupt),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

/// `create_dir_all`, but directories it creates are owner-only (0700) on unix.
pub(crate) fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Like [`write_private`], but fails with `AlreadyExists` instead of truncating an existing file.
pub(crate) fn create_private_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

fn cipher(key: &[u8; 32]) -> Result<XChaCha20Poly1305, SessionError> {
    let key = Key::<XChaCha20Poly1305>::try_from(&key[..]).map_err(|_| SessionError::Corrupt)?;
    Ok(XChaCha20Poly1305::new(&key))
}

fn encrypt(key: &[u8; 32], plain: &[u8]) -> Result<Vec<u8>, SessionError> {
    let nonce = XNonce::generate();
    let ct = cipher(key)?
        .encrypt(&nonce, plain)
        .map_err(|_| SessionError::Corrupt)?;
    let mut out = Vec::with_capacity(MAGIC.len() + NONCE_LEN + ct.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(nonce.as_slice());
    out.extend_from_slice(&ct);
    Ok(out)
}

fn decrypt(key: &[u8; 32], bytes: &[u8]) -> Result<Vec<u8>, SessionError> {
    if bytes.len() < MAGIC.len() + NONCE_LEN || &bytes[..MAGIC.len()] != MAGIC {
        return Err(SessionError::Corrupt);
    }
    let nonce = XNonce::try_from(&bytes[MAGIC.len()..MAGIC.len() + NONCE_LEN])
        .map_err(|_| SessionError::Corrupt)?;
    cipher(key)?
        .decrypt(&nonce, &bytes[MAGIC.len() + NONCE_LEN..])
        .map_err(|_| SessionError::Corrupt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const KEY: [u8; 32] = [7; 32];

    #[test]
    fn roundtrip_and_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = SessionFile::new(dir.path());
        assert_eq!(file.load(&KEY).unwrap(), SessionData::default());
        let data = SessionData {
            cookies: "[]".into(),
            mijn_token: None,
            logged_in_at: Some(42),
        };
        file.save(&KEY, &data).unwrap();
        assert_eq!(file.load(&KEY).unwrap(), data);
        let raw = std::fs::read(dir.path().join("session.bin")).unwrap();
        assert_eq!(&raw[..4], b"WHS1");
        assert!(!String::from_utf8_lossy(&raw).contains("logged_in_at"));
    }

    #[test]
    fn wrong_key_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let file = SessionFile::new(dir.path());
        file.save(&KEY, &SessionData::default()).unwrap();
        assert!(matches!(file.load(&[8; 32]), Err(SessionError::Corrupt)));
    }

    #[cfg(unix)]
    #[test]
    fn file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = SessionFile::new(dir.path());
        file.save(&KEY, &SessionData::default()).unwrap();
        let mode = std::fs::metadata(dir.path().join("session.bin"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn created_state_dir_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path().join("a").join("state");
        SessionFile::new(&saved)
            .save(&KEY, &SessionData::default())
            .unwrap();
        assert_eq!(mode(&saved), 0o700);
        let locked = dir.path().join("b").join("state");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let guard = rt
            .block_on(SessionFile::new(&locked).lock(Duration::from_secs(1)))
            .unwrap();
        drop(guard);
        assert_eq!(mode(&locked), 0o700);
    }

    #[tokio::test]
    async fn second_lock_waits_then_times_out() {
        let dir = tempfile::tempdir().unwrap();
        let a = SessionFile::new(dir.path());
        let b = SessionFile::new(dir.path());
        let guard = a.lock(Duration::from_secs(1)).await.unwrap();
        let Err(e) = b.lock(Duration::from_millis(120)).await else {
            panic!("the second lock was taken");
        };
        assert!(matches!(e, SessionError::LockTimeout(_)), "{e}");
        // a long upload or download in this process holds the lock too
        assert!(
            e.to_string().starts_with(
                "the session is busy (another request or a file transfer may be running); try \
                 again shortly"
            ),
            "{e}"
        );
        drop(guard);
        b.lock(Duration::from_millis(120)).await.unwrap();
    }

    #[tokio::test]
    async fn login_lock_is_exclusive_and_checkable() {
        let dir = tempfile::tempdir().unwrap();
        let a = LoginLock::new(dir.path());
        let b = LoginLock::new(dir.path());
        a.check().unwrap();
        let guard = a.acquire(Duration::from_millis(50)).await.unwrap();
        assert!(dir.path().join("login.lock").exists());
        assert!(matches!(b.check(), Err(SessionError::LoginInProgress)));
        let started = Instant::now();
        assert!(matches!(
            b.acquire(Duration::from_millis(100)).await,
            Err(SessionError::LoginInProgress)
        ));
        assert!(started.elapsed() >= Duration::from_millis(100));
        drop(guard);
        b.check().unwrap();
        b.acquire(Duration::from_millis(50)).await.unwrap();
    }

    #[test]
    fn login_checks_do_not_trip_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let a = LoginLock::new(dir.path());
        let b = LoginLock::new(dir.path());
        let _shared = a.try_lock(true).unwrap().unwrap();
        b.check().unwrap();
        assert!(b.try_lock(false).unwrap().is_none());
    }

    #[test]
    fn key_file_is_created_once_and_reused() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        let kf = KeyFile::new(&state);
        assert!(!kf.path().exists());
        let k1 = kf.load_or_create().unwrap();
        let k2 = KeyFile::new(&state).load_or_create().unwrap();
        assert_eq!(k1, k2);
        assert_ne!(k1, [0u8; 32]);
        assert_eq!(std::fs::read(kf.path()).unwrap(), k1.to_vec());
        // only session.key is left behind (no temp files)
        let names: Vec<_> = std::fs::read_dir(&state)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, vec!["session.key".to_string()]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(kf.path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn short_key_file_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let kf = KeyFile::new(dir.path());
        std::fs::write(kf.path(), b"too short").unwrap();
        assert!(matches!(kf.load_or_create(), Err(SessionError::Corrupt)));
        // and it is not silently replaced
        assert_eq!(std::fs::read(kf.path()).unwrap(), b"too short");
    }

    #[test]
    fn debug_redacts_cookies() {
        let data = SessionData {
            cookies: "SECRET-COOKIE-VALUE".into(),
            mijn_token: None,
            logged_in_at: Some(1),
        };
        let shown = format!("{data:?}");
        assert!(!shown.contains("SECRET-COOKIE-VALUE"));
        assert!(shown.contains("<redacted 19 bytes>"));
    }
}
