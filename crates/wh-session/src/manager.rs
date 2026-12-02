//! The re-auth ladder (spec §6.3): current session → silent ADFS SSO → silent Entra → LoginRequired.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;
use tokio::sync::{Mutex, OwnedMutexGuard};
use wh_auth::entra::{self, TokenSet, now};
use wh_auth::sites::{login_ans, login_brightspace, same_site, silent_sign_in_possible};
use wh_auth::{
    AdfsOptions, AuthError, Credentials, Endpoints, MfaHandler, Mode, NoInteraction, is_adfs,
};
use wh_http::{Http, Page, jar_from_json, jar_to_json};

use crate::error::SessionError;
use crate::secrets::{SESSION_KEY, SecretStore, password_key};
use crate::store::{KeyFile, LockGuard, LoginLock, SessionData, SessionFile};

const LOCK_WAIT: Duration = Duration::from_secs(30);
/// How long a login waits for `login.lock` (only ever held briefly, unless another login runs).
const LOGIN_LOCK_WAIT: Duration = Duration::from_secs(1);
const TOKEN_MARGIN_SECS: u64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Ans,
    Brightspace,
    Mijn,
}

impl Source {
    pub const ALL: [Source; 3] = [Source::Ans, Source::Brightspace, Source::Mijn];

    pub fn as_str(self) -> &'static str {
        match self {
            Source::Ans => "ans",
            Source::Brightspace => "brightspace",
            Source::Mijn => "mijn",
        }
    }
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SourceState {
    Active,
    /// The site's own session is gone, but it renews without 2FA on the next request: the
    /// identity provider (ADFS or SURFconext) was checked to still sign the student in.
    Renewable,
    LoginRequired,
    Error {
        message: String,
    },
}

impl SourceState {
    fn from_auth(result: &Result<(), AuthError>) -> Self {
        match result {
            Ok(()) => SourceState::Active,
            Err(AuthError::LoginRequired) => SourceState::LoginRequired,
            Err(e) => SourceState::Error {
                message: e.to_string(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceStatus {
    pub source: Source,
    #[serde(flatten)]
    pub state: SourceState,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub account: String,
    pub logged_in_at: Option<u64>,
    pub sources: Vec<SourceStatus>,
}

/// How [`SessionManager::with_session`] got a working session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Renewal {
    /// The stored session worked.
    None,
    /// Renewed without 2FA (ADFS SSO for Brightspace, refresh token or SSO for mijn).
    Silent,
    /// Ans was logged in again without 2FA. Ans allows one session per user, so this ended the
    /// student's Ans session in the browser (spec §6.3): tools should say so.
    SilentAnsRelogin,
}

/// What the closure of [`SessionManager::with_session`] works with: a client on the session's
/// cookie jar (every cookie it receives is saved afterwards) and, for mijn, the access token.
///
/// Use it only inside the closure: never move it (or its `http`) into a spawned task that
/// outlives the call. The jar is saved and the session lock released when `with_session`
/// returns, so later requests would run without the lock and their cookies would be lost.
#[derive(Clone)]
pub struct Site {
    pub source: Source,
    pub http: Http,
    /// A valid mijn.windesheim access token (only for [`Source::Mijn`]).
    pub mijn_token: Option<TokenSet>,
    ep: Endpoints,
}

impl Site {
    pub fn endpoints(&self) -> &Endpoints {
        &self.ep
    }

    /// Whether `page` shows that the site's own session is gone, so that a silent re-login and
    /// one retry can help: HTTP 401 anywhere; Ans redirecting to `/users/sign_in` or to its
    /// identity providers (ADFS, SURFconext); Brightspace redirecting to `/d2l/login` or to
    /// ADFS. The closure then returns [`SessionError::SignedOut`].
    pub fn signed_out(&self, page: &Page) -> bool {
        if page.status == 401 {
            return true;
        }
        match self.source {
            Source::Ans => {
                is_adfs(&page.url)
                    || is_surfconext(&page.url)
                    || (same_site(&page.url, &self.ep.ans)
                        && page.url.path().starts_with("/users/sign_in"))
            }
            Source::Brightspace => {
                is_adfs(&page.url)
                    || (same_site(&page.url, &self.ep.brightspace)
                        && page.url.path().starts_with("/d2l/login"))
            }
            Source::Mijn => false,
        }
    }
}

/// A SURFconext host (`surfconext.nl` or a subdomain), where Ans sends a signed-out user.
fn is_surfconext(url: &url::Url) -> bool {
    url.host_str()
        .is_some_and(|h| h == "surfconext.nl" || h.ends_with(".surfconext.nl"))
}

/// Where the session file's encryption key is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyStorage {
    /// The OS keychain (the normal case).
    Keychain,
    /// `session.key` in the state dir, because no keychain is available.
    KeyFile,
}

impl std::fmt::Display for KeyStorage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            KeyStorage::Keychain => "keychain",
            KeyStorage::KeyFile => "key file (no keychain available)",
        })
    }
}

pub struct SessionManager<S: SecretStore> {
    /// Shared with the blocking pool, where async paths run keychain calls.
    secrets: Arc<S>,
    state_dir: PathBuf,
    file: SessionFile,
    login_lock: LoginLock,
    key_file: KeyFile,
    /// Set once `key()` had to fall back to the key file.
    key_file_used: AtomicBool,
    ep: Endpoints,
    account: String,
    /// How long a call waits for another process to release the session lock.
    lock_wait: Duration,
    /// In-process queue in front of the session lock file: parallel calls in this process wait
    /// their turn (FIFO, no timeout) instead of polling the file lock and timing out.
    queue: Arc<Mutex<()>>,
}

/// The session lock: this process's turn in the queue, then the lock file (other processes).
struct SessionLock {
    // dropped first, so the next caller in the queue finds the file free
    _file: LockGuard,
    _queue: OwnedMutexGuard<()>,
}

/// An open session: holds the lock until dropped.
struct Open {
    _guard: SessionLock,
    key: [u8; 32],
    data: SessionData,
    http: Http,
}

/// An open session that is saved when dropped, so cookies and tokens survive a cancelled call
/// or a panicking closure. Call [`Saving::save`] on the normal path to see the error.
struct Saving<'a, S: SecretStore + 'static> {
    manager: &'a SessionManager<S>,
    open: Open,
    saved: bool,
}

impl<S: SecretStore + 'static> Saving<'_, S> {
    fn save(&mut self) -> Result<(), SessionError> {
        self.saved = true;
        self.manager.persist(&mut self.open)
    }
}

impl<S: SecretStore + 'static> std::ops::Deref for Saving<'_, S> {
    type Target = Open;
    fn deref(&self) -> &Open {
        &self.open
    }
}

impl<S: SecretStore + 'static> std::ops::DerefMut for Saving<'_, S> {
    fn deref_mut(&mut self) -> &mut Open {
        &mut self.open
    }
}

impl<S: SecretStore + 'static> Drop for Saving<'_, S> {
    fn drop(&mut self) {
        if !self.saved
            && let Err(e) = self.save()
        {
            eprintln!("windesheim-mcp: warning: could not save the session: {e}");
        }
    }
}

/// A login's working state. The session lock is not held while it lives; it is taken briefly
/// for each save. Dropped with unsaved changes, it saves once more (best effort), so the cookies of
/// a cancelled login survive.
struct LoginState<'a, S: SecretStore + 'static> {
    manager: &'a SessionManager<S>,
    key: [u8; 32],
    data: SessionData,
    http: Http,
    done: bool,
}

impl<S: SecretStore + 'static> LoginState<'_, S> {
    /// Save cookies and data under the session lock.
    async fn save(&mut self) -> Result<(), SessionError> {
        let _guard = self.manager.lock_session().await?;
        self.write()?;
        self.done = true;
        Ok(())
    }

    fn write(&mut self) -> Result<(), SessionError> {
        self.data.cookies = jar_to_json(self.http.cookies())?;
        self.manager.file.save(&self.key, &self.data)
    }
}

impl<S: SecretStore + 'static> Drop for LoginState<'_, S> {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let saved = match self.manager.file.try_lock_now() {
            Ok(Some(_guard)) => self.write(),
            Ok(None) => Err(SessionError::LockTimeout(String::from("session.lock"))),
            Err(e) => Err(e),
        };
        if let Err(e) = saved {
            eprintln!("windesheim-mcp: warning: could not save the session: {e}");
        }
    }
}

/// The account's credentials: `WINDESHEIM_PASSWORD` or the keychain (see [`password_from`]).
fn credentials_from<S: SecretStore + ?Sized>(
    secrets: &S,
    account: &str,
) -> Result<Credentials, SessionError> {
    let password = password_from(std::env::var("WINDESHEIM_PASSWORD").ok(), || {
        secrets.get(&password_key(account))
    })?;
    Ok(Credentials {
        username: account.to_owned(),
        password,
    })
}

/// The session key from the keychain, created there on first use; `None` when the keychain is
/// unavailable (the key file is used then).
fn keychain_key<S: SecretStore + ?Sized>(secrets: &S) -> Result<Option<[u8; 32]>, SessionError> {
    match secrets.get(SESSION_KEY) {
        Ok(Some(k)) => k.try_into().map(Some).map_err(|_| SessionError::Corrupt),
        Ok(None) => {
            let mut k = [0u8; 32];
            rand::fill(&mut k);
            match secrets.set(SESSION_KEY, &k) {
                Ok(()) => Ok(Some(k)),
                Err(SessionError::Keychain(_)) => Ok(None),
                Err(e) => Err(e),
            }
        }
        Err(SessionError::Keychain(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

fn login_required(e: AuthError) -> SessionError {
    match e {
        AuthError::LoginRequired => SessionError::LoginRequired,
        other => other.into(),
    }
}

/// Which password to use: `WINDESHEIM_PASSWORD` (`env`, when non-empty) wins; otherwise the
/// keychain. The keychain is only asked when the env var is unset or empty, and its error is
/// returned as is (a system without a keychain then needs the env var).
pub fn password_from(
    env: Option<String>,
    keychain: impl FnOnce() -> Result<Option<Vec<u8>>, SessionError>,
) -> Result<String, SessionError> {
    if let Some(pw) = env.filter(|p| !p.is_empty()) {
        return Ok(pw);
    }
    match keychain()? {
        Some(bytes) => String::from_utf8(bytes).map_err(|_| SessionError::Corrupt),
        None => Err(SessionError::NoPassword),
    }
}

impl<S: SecretStore + 'static> SessionManager<S> {
    pub fn new(secrets: S, state_dir: &Path, ep: Endpoints, account: String) -> Self {
        Self {
            secrets: Arc::new(secrets),
            state_dir: state_dir.to_path_buf(),
            file: SessionFile::new(state_dir),
            login_lock: LoginLock::new(state_dir),
            key_file: KeyFile::new(state_dir),
            key_file_used: AtomicBool::new(false),
            ep,
            account,
            lock_wait: LOCK_WAIT,
            queue: Arc::new(Mutex::new(())),
        }
    }

    /// Wait for this process's turn (no timeout), then for the lock file (`lock_wait`, then
    /// `LockTimeout`: another process holds the session).
    async fn lock_session(&self) -> Result<SessionLock, SessionError> {
        let queue = self.queue.clone().lock_owned().await;
        let file = self.file.lock(self.lock_wait).await?;
        Ok(SessionLock {
            _file: file,
            _queue: queue,
        })
    }

    /// How long a call waits for another process to release the session lock (default 30 s).
    pub fn with_lock_wait(mut self, wait: Duration) -> Self {
        self.lock_wait = wait;
        self
    }

    /// Where the session key is kept: the keychain, or the key file when no keychain is
    /// available (probes the keychain unless a key-file fallback already happened).
    pub fn key_storage(&self) -> KeyStorage {
        if self.key_file_used.load(Ordering::Relaxed) {
            return KeyStorage::KeyFile;
        }
        match self.secrets.get(SESSION_KEY) {
            Err(SessionError::Keychain(_)) => KeyStorage::KeyFile,
            _ => KeyStorage::Keychain,
        }
    }

    /// Save the redacted page of a `SiteChanged` error to the debug dir (see [`crate::debug`]).
    fn dumped(&self, e: AuthError) -> AuthError {
        crate::debug::save_error_dump(&self.state_dir, e)
    }

    pub fn account(&self) -> &str {
        &self.account
    }

    /// The sites' base URLs.
    pub fn endpoints(&self) -> &Endpoints {
        &self.ep
    }

    /// The state directory: session file, debug dumps (`debug/`) and the default downloads dir.
    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    pub fn credentials(&self) -> Result<Credentials, SessionError> {
        credentials_from(&*self.secrets, &self.account)
    }

    /// [`Self::credentials`] for async callers: the keychain call runs on the blocking pool.
    async fn credentials_off_runtime(&self) -> Result<Credentials, SessionError> {
        let account = self.account.clone();
        self.keychain(move |s| credentials_from(s, &account)).await
    }

    /// Run a keychain call on tokio's blocking pool: keychain backends block (D-Bus, the
    /// Security framework, Credential Manager) and must not stall the async worker threads.
    async fn keychain<T, F>(&self, f: F) -> Result<T, SessionError>
    where
        T: Send + 'static,
        F: FnOnce(&S) -> Result<T, SessionError> + Send + 'static,
    {
        let secrets = self.secrets.clone();
        match tokio::task::spawn_blocking(move || f(&secrets)).await {
            Ok(result) => result,
            Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
            Err(_) => Err(SessionError::Keychain(
                "the keychain call was cancelled".into(),
            )),
        }
    }

    pub fn store_password(&self, password: &str) -> Result<(), SessionError> {
        self.secrets
            .set(&password_key(&self.account), password.as_bytes())
    }

    /// The session key from the keychain (created there on first use); only when the keychain
    /// itself is unavailable, from `session.key` in the state dir (spec §6.1). Callers hold the
    /// session lock, so two processes cannot both create a key.
    async fn key(&self) -> Result<[u8; 32], SessionError> {
        if let Some(key) = self.keychain(keychain_key).await? {
            return Ok(key);
        }
        self.key_file_used.store(true, Ordering::Relaxed);
        self.key_file.load_or_create()
    }

    /// Lock and load the session; fails fast while an interactive login runs. The login lock is
    /// checked under the session lock: a call that waited for the session lock must not run
    /// between a login's load and its save.
    async fn open(&self) -> Result<Open, SessionError> {
        let guard = self.lock_session().await?;
        self.login_lock.check()?;
        let key = self.key().await?;
        let data = self.file.load(&key)?;
        Self::open_with(guard, key, data)
    }

    /// [`Self::open`], saved when dropped (see [`Saving`]).
    async fn open_saving(&self) -> Result<Saving<'_, S>, SessionError> {
        Ok(Saving {
            manager: self,
            open: self.open().await?,
            saved: false,
        })
    }

    fn open_with(
        guard: SessionLock,
        key: [u8; 32],
        data: SessionData,
    ) -> Result<Open, SessionError> {
        let http = Http::new(jar_from_json(&data.cookies)?)?;
        Ok(Open {
            _guard: guard,
            key,
            data,
            http,
        })
    }

    fn persist(&self, open: &mut Open) -> Result<(), SessionError> {
        open.data.cookies = jar_to_json(open.http.cookies())?;
        self.file.save(&open.key, &open.data)
    }

    /// Full login with 2FA: Ans first (sets up the ADFS session), then Brightspace silently and
    /// mijn.windesheim on that session (Entra's own 2FA, if it ever asks, goes to `handler`).
    ///
    /// Holds `login.lock` throughout, so a second login fails fast with `LoginInProgress` (no
    /// second push). The session lock is only taken to load the session and to save results.
    pub async fn login<H: MfaHandler>(
        &self,
        handler: &H,
        opts: &AdfsOptions,
    ) -> Result<Vec<SourceStatus>, SessionError> {
        let _login = self.login_lock.acquire(LOGIN_LOCK_WAIT).await?;
        // before anything is loaded or saved: no password must not touch the session file
        let creds = self.credentials_off_runtime().await?;
        let (key, data) = self.load_for_login().await?;
        let http = Http::new(jar_from_json(&data.cookies)?)?;
        let mut open = LoginState {
            manager: self,
            key,
            data,
            http,
            done: false,
        };
        let mode = Mode::Interactive {
            creds: &creds,
            handler,
            opts,
        };
        let ans = login_ans(&open.http, &self.ep, &mode)
            .await
            .map_err(|e| self.dumped(e));
        if ans.is_ok() {
            open.data.logged_in_at = Some(now());
        }
        // save even on failure: a half-finished ADFS session is still useful for a retry
        open.save().await?;
        ans?;
        // the jar changes again below
        open.done = false;

        let silent = Mode::<NoInteraction>::Silent;
        let bs = login_brightspace(&open.http, &self.ep, &silent)
            .await
            .map_err(|e| self.dumped(e));
        // interactive: should Entra ask for its own 2FA, the user is still there to answer it
        let mijn = entra::authorize(&open.http, &self.ep, &self.ep.mijn, &self.account, &mode)
            .await
            .map_err(|e| self.dumped(e));
        let mijn_state = match mijn {
            Ok(token) => {
                open.data.mijn_token = Some(token);
                SourceState::Active
            }
            Err(e) => SourceState::from_auth(&Err(e)),
        };
        open.save().await?;
        Ok(vec![
            SourceStatus {
                source: Source::Ans,
                state: SourceState::Active,
            },
            SourceStatus {
                source: Source::Brightspace,
                state: SourceState::from_auth(&bs),
            },
            SourceStatus {
                source: Source::Mijn,
                state: mijn_state,
            },
        ])
    }

    /// The session key and the session for a login, under the session lock (released right
    /// away). The key is read (or created, on first run) under the lock too, so two processes
    /// cannot both create one. A corrupt or undecryptable file must not block
    /// re-authentication: start from an empty session.
    async fn load_for_login(&self) -> Result<([u8; 32], SessionData), SessionError> {
        let _guard = self.lock_session().await?;
        let key = self.key().await?;
        let data = match self.file.load(&key) {
            Err(SessionError::Corrupt) => SessionData::default(),
            other => other?,
        };
        Ok((key, data))
    }

    /// Run `f` against `source` while holding the session lock (spec §10, phase 2): make sure the
    /// source has a session (silently), call `f`; when `f` returns [`SessionError::SignedOut`],
    /// re-authenticate silently once and call it again. The cookie jar is saved afterwards in
    /// every case, also when the call is cancelled or `f` panics (Ans rotates its session
    /// cookie on every response). Returns `f`'s value and how the session was obtained; when a
    /// renewal happened and the call still failed, the error is [`SessionError::AfterRenewal`].
    ///
    /// Use this for reads, where running `f` twice is harmless. For requests that change
    /// something (uploads, submits) use [`Self::with_session_once`].
    ///
    /// `f` is called at most twice, so it takes captured data by reference
    /// (`let url = &url; m.with_session(src, move |site| async move { site.http.get(url).await ... })`).
    pub async fn with_session<T, F, Fut>(
        &self,
        source: Source,
        f: F,
    ) -> Result<(T, Renewal), SessionError>
    where
        F: FnMut(Site) -> Fut,
        Fut: Future<Output = Result<T, SessionError>>,
    {
        self.run(source, f, true).await
    }

    /// Like [`Self::with_session`], but `f` runs at most once: on [`SessionError::SignedOut`]
    /// the session is renewed silently (so the next call works) and
    /// [`SessionError::SessionRenewed`] is returned, wrapped in [`SessionError::AfterRenewal`]
    /// (a failed renewal stays `LoginRequired`). Use this for requests that change something
    /// (uploads, submits), which must not be repeated blindly.
    pub async fn with_session_once<T, F, Fut>(
        &self,
        source: Source,
        f: F,
    ) -> Result<(T, Renewal), SessionError>
    where
        F: FnMut(Site) -> Fut,
        Fut: Future<Output = Result<T, SessionError>>,
    {
        self.run(source, f, false).await
    }

    async fn run<T, F, Fut>(
        &self,
        source: Source,
        mut f: F,
        retry: bool,
    ) -> Result<(T, Renewal), SessionError>
    where
        F: FnMut(Site) -> Fut,
        Fut: Future<Output = Result<T, SessionError>>,
    {
        let mut session = self.open_saving().await?;
        let result = self.run_with(&mut session, source, &mut f, retry).await;
        // a failed save must not hide what the call did
        if let Err(e) = session.save() {
            eprintln!("windesheim-mcp: warning: could not save the session: {e}");
        }
        result
    }

    async fn run_with<T, F, Fut>(
        &self,
        open: &mut Open,
        source: Source,
        f: &mut F,
        retry: bool,
    ) -> Result<(T, Renewal), SessionError>
    where
        F: FnMut(Site) -> Fut,
        Fut: Future<Output = Result<T, SessionError>>,
    {
        let renewal = self.prepare(open, source).await?;
        match f(self.site(open, source)).await {
            Ok(value) => Ok((value, renewal)),
            // only worth one silent renewal, and only if none happened just now
            Err(SessionError::SignedOut) if renewal == Renewal::None => {
                let renewal = self.renew(open, source).await?;
                if !retry {
                    return Err(SessionError::SessionRenewed.after(renewal));
                }
                match f(self.site(open, source)).await {
                    Ok(value) => Ok((value, renewal)),
                    Err(e) => Err(e.after(renewal)),
                }
            }
            Err(e) => Err(e.after(renewal)),
        }
    }

    fn site(&self, open: &Open, source: Source) -> Site {
        Site {
            source,
            http: open.http.clone(),
            mijn_token: match source {
                Source::Mijn => open.data.mijn_token.clone(),
                _ => None,
            },
            ep: self.ep.clone(),
        }
    }

    /// Cheap check before the first request: mijn needs a valid token; Ans and Brightspace need
    /// any cookie for their host (whether it still works shows in the response).
    async fn prepare(&self, open: &mut Open, source: Source) -> Result<Renewal, SessionError> {
        let ready = match source {
            Source::Mijn => open
                .data
                .mijn_token
                .as_ref()
                .is_some_and(|t| t.valid_for(TOKEN_MARGIN_SECS)),
            Source::Ans => self.has_cookies(&open.http, &self.ep.ans),
            Source::Brightspace => self.has_cookies(&open.http, &self.ep.brightspace),
        };
        if ready {
            Ok(Renewal::None)
        } else {
            self.renew(open, source).await
        }
    }

    /// Re-authenticate `source` without 2FA, or `LoginRequired`.
    async fn renew(&self, open: &mut Open, source: Source) -> Result<Renewal, SessionError> {
        let silent = Mode::<NoInteraction>::Silent;
        let result = match source {
            Source::Ans => login_ans(&open.http, &self.ep, &silent)
                .await
                .map(|()| Renewal::SilentAnsRelogin),
            Source::Brightspace => login_brightspace(&open.http, &self.ep, &silent)
                .await
                .map(|()| Renewal::Silent),
            Source::Mijn => self.ensure_mijn(open, true).await.map(|()| Renewal::Silent),
        };
        result.map_err(|e| login_required(self.dumped(e)))
    }

    fn has_cookies(&self, http: &Http, site: &url::Url) -> bool {
        wh_http::cookie_names(http.cookies(), site).is_ok_and(|names| !names.is_empty())
    }

    /// Make sure `source` has a working session, re-authenticating silently when possible.
    pub async fn ensure(&self, source: Source) -> Result<(), SessionError> {
        // saved also when the call is cancelled
        let mut open = self.open_saving().await?;
        let silent = Mode::<NoInteraction>::Silent;
        let result: Result<(), SessionError> = match source {
            Source::Ans => match self.probe_ans(&open.http).await {
                Ok(true) => Ok(()),
                Ok(false) => login_ans(&open.http, &self.ep, &silent)
                    .await
                    .map_err(|e| login_required(self.dumped(e))),
                Err(e) => Err(e),
            },
            Source::Brightspace => match self.probe_brightspace(&open.http).await {
                Ok(true) => Ok(()),
                Ok(false) => login_brightspace(&open.http, &self.ep, &silent)
                    .await
                    .map_err(|e| login_required(self.dumped(e))),
                Err(e) => Err(e),
            },
            Source::Mijn => self
                .ensure_mijn(&mut open, false)
                .await
                .map_err(|e| login_required(self.dumped(e))),
        };
        // rotated cookies are kept whatever happened above
        open.save()?;
        result
    }

    /// A valid mijn token: kept when still valid (unless `force`), else refreshed, else a silent
    /// authorize on the ADFS session.
    async fn ensure_mijn(&self, open: &mut Open, force: bool) -> Result<(), AuthError> {
        if !force
            && open
                .data
                .mijn_token
                .as_ref()
                .is_some_and(|t| t.valid_for(TOKEN_MARGIN_SECS))
        {
            return Ok(());
        }
        let refreshed = match open
            .data
            .mijn_token
            .as_ref()
            .and_then(|t| t.refresh_token.clone())
        {
            Some(rt) => entra::refresh(&open.http, &self.ep, &self.ep.mijn, &rt)
                .await
                .ok(),
            None => None,
        };
        let token: TokenSet = match refreshed {
            Some(t) => t,
            None => {
                entra::authorize(
                    &open.http,
                    &self.ep,
                    &self.ep.mijn,
                    &self.account,
                    &Mode::<NoInteraction>::Silent,
                )
                .await?
            }
        };
        open.data.mijn_token = Some(token);
        Ok(())
    }

    /// Ans answers `/my/results` with a redirect to `/users/sign_in` when the session is gone.
    async fn probe_ans(&self, http: &Http) -> Result<bool, SessionError> {
        let page = http
            .get(&self.ep.ans.join("/my/results").map_err(AuthError::from)?)
            .await?;
        Ok(page.status == 200
            && same_site(&page.url, &self.ep.ans)
            && !page.url.path().starts_with("/users/sign_in"))
    }

    async fn probe_brightspace(&self, http: &Http) -> Result<bool, SessionError> {
        let url = self
            .ep
            .brightspace
            .join("/d2l/api/lp/1.43/users/whoami")
            .map_err(AuthError::from)?;
        let page = http.get(&url).await?;
        Ok(page.status == 200 && page.body.trim_start().starts_with('{'))
    }

    /// `Renewable` when a silent sign-in to `site` (from `start`) would succeed, else
    /// `LoginRequired`; checked without starting a site session (see [`silent_sign_in_possible`]).
    async fn renewable(
        &self,
        http: &Http,
        start: Result<url::Url, url::ParseError>,
        site: &url::Url,
    ) -> SourceState {
        let result = match start {
            Ok(start) => silent_sign_in_possible(http, &start, site).await,
            Err(e) => Err(AuthError::from(e)),
        };
        match result {
            Ok(true) => SourceState::Renewable,
            Ok(false) => SourceState::LoginRequired,
            Err(e) => SourceState::Error {
                message: self.dumped(e).to_string(),
            },
        }
    }

    /// Current state per source, without 2FA and without starting a new Ans or Brightspace
    /// session. A source whose own session is gone is `Renewable` only when its silent sign-in
    /// was checked to work up to the identity provider (the ADFS or SURFconext session can have
    /// expired although its cookies are still stored). An expired mijn token is renewed (refresh
    /// token or silent sign-in), so mijn is `Active` or `LoginRequired` (also without a token).
    pub async fn status(&self) -> Result<Status, SessionError> {
        // saved also when the call is cancelled
        let mut open = self.open_saving().await?;
        let ans = match self.probe_ans(&open.http).await {
            Ok(true) => SourceState::Active,
            Ok(false) => {
                self.renewable(&open.http, Ok(self.ep.ans_login_url()), &self.ep.ans)
                    .await
            }
            Err(e) => SourceState::Error {
                message: e.to_string(),
            },
        };
        let bs = match self.probe_brightspace(&open.http).await {
            Ok(true) => SourceState::Active,
            Ok(false) => {
                self.renewable(
                    &open.http,
                    self.ep.brightspace.join("/d2l/login"),
                    &self.ep.brightspace,
                )
                .await
            }
            Err(e) => SourceState::Error {
                message: e.to_string(),
            },
        };
        // without any token there is nothing to renew: mijn's first token comes from `login`
        let mijn = if open.data.mijn_token.is_none() {
            SourceState::LoginRequired
        } else {
            match self.ensure_mijn(&mut open, false).await {
                Ok(()) => SourceState::Active,
                Err(AuthError::LoginRequired) => SourceState::LoginRequired,
                Err(e) => SourceState::Error {
                    message: self.dumped(e).to_string(),
                },
            }
        };
        open.save()?;
        Ok(Status {
            account: self.account.clone(),
            logged_in_at: open.data.logged_in_at,
            sources: vec![
                SourceStatus {
                    source: Source::Ans,
                    state: ans,
                },
                SourceStatus {
                    source: Source::Brightspace,
                    state: bs,
                },
                SourceStatus {
                    source: Source::Mijn,
                    state: mijn,
                },
            ],
        })
    }

    /// Remove the session file under the session lock, so a concurrent login cannot resurrect it.
    pub async fn logout(&self, forget_password: bool) -> Result<(), SessionError> {
        self.logout_reporting(forget_password).await.map(|_| ())
    }

    /// Like [`Self::logout`]; returns whether a session file existed.
    pub async fn logout_reporting(&self, forget_password: bool) -> Result<bool, SessionError> {
        // a running login would write the session again when it finishes
        let _guard = self.lock_session().await?;
        self.login_lock.check()?;
        let existed = self.file.remove_existing()?;
        if forget_password {
            let key = password_key(&self.account);
            self.keychain(move |s| s.delete(&key)).await?;
        }
        Ok(existed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keychain_down() -> Result<Option<Vec<u8>>, SessionError> {
        Err(SessionError::Keychain("no secret service".into()))
    }

    fn site(source: Source) -> Site {
        Site {
            source,
            http: Http::with_empty_jar().unwrap(),
            mijn_token: None,
            ep: Endpoints::for_base(&"https://site.example/".parse().unwrap()),
        }
    }

    fn page(url: &str, status: u16) -> Page {
        Page {
            url: url.parse().unwrap(),
            status,
            body: String::new(),
        }
    }

    #[test]
    fn signed_out_pages() {
        let ans = site(Source::Ans);
        assert!(ans.signed_out(&page("https://site.example/users/sign_in", 200)));
        assert!(ans.signed_out(&page("https://site.example/x", 401)));
        assert!(!ans.signed_out(&page("https://site.example/my/results", 200)));
        assert!(!ans.signed_out(&page("https://site.example/x", 403)));
        assert!(ans.signed_out(&page(
            "https://site.example/users/sign_in?reason=session_limited",
            200
        )));
        // Ans sent us to the identity provider: the session is gone too
        assert!(ans.signed_out(&page("https://sts.example/adfs/ls/?SAMLRequest=x", 200)));
        assert!(ans.signed_out(&page(
            "https://engine.surfconext.nl/authentication/idp/single-sign-on",
            200
        )));
        assert!(!ans.signed_out(&page("https://notsurfconext.nl/x", 200)));
        let bs = site(Source::Brightspace);
        assert!(bs.signed_out(&page("https://site.example/d2l/login?x=1", 200)));
        assert!(bs.signed_out(&page("https://sts.example/adfs/ls/", 200)));
        // a course without a grades tool answers 403: not a lost session
        assert!(!bs.signed_out(&page("https://site.example/d2l/api/le/1.0/1/grades", 403)));
        let mijn = site(Source::Mijn);
        assert!(mijn.signed_out(&page("https://api.example/graphql", 401)));
        assert!(!mijn.signed_out(&page("https://api.example/graphql", 200)));
        assert_eq!(mijn.endpoints().ans.as_str(), "https://site.example/");
    }

    #[test]
    fn env_password_wins_over_keychain() {
        let pw = password_from(Some("from-env".into()), || {
            panic!("keychain must not be asked when the env var is set")
        })
        .unwrap();
        assert_eq!(pw, "from-env");
    }

    #[test]
    fn empty_env_falls_back_to_keychain() {
        let pw =
            password_from(Some(String::new()), || Ok(Some(b"from-keychain".to_vec()))).unwrap();
        assert_eq!(pw, "from-keychain");
        let pw = password_from(None, || Ok(Some(b"from-keychain".to_vec()))).unwrap();
        assert_eq!(pw, "from-keychain");
    }

    #[test]
    fn keychain_error_without_env_is_returned() {
        let err = password_from(None, keychain_down).unwrap_err();
        assert!(
            matches!(err, SessionError::Keychain(ref m) if m == "no secret service"),
            "{err:?}"
        );
        // with the env var the broken keychain does not matter
        assert_eq!(password_from(Some("e".into()), keychain_down).unwrap(), "e");
    }

    #[test]
    fn nothing_anywhere_is_no_password() {
        assert!(matches!(
            password_from(None, || Ok(None)),
            Err(SessionError::NoPassword)
        ));
        assert!(matches!(
            password_from(None, || Ok(Some(vec![0xff, 0xfe]))),
            Err(SessionError::Corrupt)
        ));
    }
}
