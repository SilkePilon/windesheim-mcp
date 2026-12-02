//! Files on disk for every source: safe names for downloaded files, atomic saving (a
//! temporary part file renamed only when complete, never overwriting), streaming a response body
//! to a directory with an idle limit, and streaming a local file as an upload body with progress.
//! None of this touches a session: transfers run outside the session lock.

use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncWriteExt, ReadBuf};

use crate::client::HttpError;

const MAX_NAME_BYTES: usize = 180;

/// The file name from a `Content-Disposition` header: `filename*=UTF-8''…` (percent-encoded)
/// wins over `filename="…"`. A quoted value may contain `;` and escaped quotes.
pub fn disposition_name(header: &str) -> Option<String> {
    let mut plain = None;
    let mut encoded = None;
    for (key, value) in disposition_params(header) {
        if key == "filename*" {
            let raw = value
                .split_once("''")
                .map_or(value.as_str(), |(_, rest)| rest);
            if let Ok(name) = percent_encoding::percent_decode_str(raw).decode_utf8() {
                encoded = Some(name.into_owned());
            }
        } else if key == "filename" {
            plain = Some(value);
        }
    }
    encoded.or(plain).filter(|n| !n.is_empty())
}

/// The `key=value` parameters after the disposition type. Keys are lower-cased; a quoted value is
/// unquoted and its escapes resolved.
fn disposition_params(header: &str) -> Vec<(String, String)> {
    split_unquoted(header)
        .into_iter()
        .skip(1)
        .filter_map(|part| {
            let (key, value) = part.split_once('=')?;
            Some((key.trim().to_ascii_lowercase(), unquote(value.trim())))
        })
        .collect()
}

/// `s` split at each `;` that is outside double quotes.
fn split_unquoted(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut start, mut quoted, mut escaped) = (0, false, false);
    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
        } else if quoted && c == '\\' {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        } else if c == ';' && !quoted {
            parts.push(&s[start..i]);
            start = i + 1;
        }
    }
    parts.push(&s[start..]);
    parts
}

fn unquote(value: &str) -> String {
    let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
        return value.to_owned();
    };
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A name that is safe as a file name on every OS: the last path component, without control and
/// reserved characters, not empty, not a reserved Windows device name, at most 180 bytes (the
/// extension is kept, and the name never ends in a dot or a space).
pub fn safe_file_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = last
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut name = cleaned
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_owned();
    if name.is_empty() {
        name = "download".to_owned();
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_uppercase();
    if is_device_name(&stem) {
        name.insert(0, '_');
    }
    if name.len() > MAX_NAME_BYTES {
        let (base, ext) = match name.rfind('.') {
            Some(i) if name.len() - i <= 16 => (&name[..i], &name[i..]),
            _ => (name.as_str(), ""),
        };
        let mut cut = MAX_NAME_BYTES - ext.len();
        while !base.is_char_boundary(cut) {
            cut -= 1;
        }
        let base = base[..cut].trim_end_matches(['.', ' ']);
        name = format!("{base}{ext}");
    }
    name
}

/// `CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`, `COM0`–`COM9` and `LPT0`–`LPT9`, also with the
/// superscript digits ¹ ² ³. `stem` is the upper-cased part before the first dot.
fn is_device_name(stem: &str) -> bool {
    const NUMBERS: [&str; 13] = [
        "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "¹", "²", "³",
    ];
    matches!(stem, "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ["COM", "LPT"]
            .iter()
            .any(|p| stem.strip_prefix(p).is_some_and(|n| NUMBERS.contains(&n)))
}

/// A random number for a temporary name (no extra dependency).
fn random_u64() -> u64 {
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

/// A new temporary file in `dir` for the download of `name`: `.<name>.part-<random>`, mode 0600.
/// The file is created synchronously (one short `open`, no `.await`), so no cancellation can fall
/// between its creation and its guard: a `tokio::fs` open runs on a blocking thread that would go
/// on (and create the file) after the guard was dropped.
pub fn create_part(dir: &Path, name: &str) -> std::io::Result<(tokio::fs::File, Partial)> {
    for _ in 0..100 {
        let part = dir.join(format!(".{name}.part-{:016x}", random_u64()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        match options.open(&part) {
            Ok(file) => return Ok((tokio::fs::File::from_std(file), Partial(Some(part)))),
            // not ours: never delete it
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no free temporary file name"))
}

/// Give the finished `part` the name `name` in `dir`, or `name (1)`, `name (2)`, … before the
/// extension: the first name that no file has. A hard link fails with `AlreadyExists` instead of
/// replacing a file, so nothing is ever overwritten.
pub fn publish(part: &Path, dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for n in 0..1000 {
        let candidate = if n == 0 {
            dir.join(name)
        } else {
            dir.join(format!("{stem} ({n}){ext}"))
        };
        let linked = match std::fs::hard_link(part, &candidate) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
                // no hard links here (some file systems): reserve the name, then move the file
                publish_without_links(part, &candidate, |from, to| std::fs::rename(from, to))
            }
            other => other,
        };
        match linked {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other(format!(
        "no free file name for {name}"
    )))
}

/// The fallback of [`publish`]: reserve `target` with `create_new` (an existing file is never
/// touched: `AlreadyExists`), then `rename` the part over the empty placeholder; when that fails,
/// copy the content into the placeholder and remove the part. The placeholder is removed again on
/// any failure.
fn publish_without_links(
    part: &Path,
    target: &Path,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    let moved = rename(part, target).or_else(|_| {
        std::fs::copy(part, target)?;
        std::fs::remove_file(part)
    });
    if moved.is_err() {
        let _ = std::fs::remove_file(target);
    }
    moved
}

/// Removes the temporary file when dropped: after an error, and when the download future is
/// dropped (cancelled). A published file has already been linked under its own name.
pub struct Partial(Option<PathBuf>);

impl Partial {
    /// The temporary file.
    pub fn path(&self) -> &Path {
        self.0.as_deref().unwrap_or(Path::new(""))
    }
}

impl Drop for Partial {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Why saving a response body failed.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    /// The directory or the file could not be written.
    #[error("{0}")]
    Io(String),
    /// The connection failed while the body was read.
    #[error(transparent)]
    Http(#[from] HttpError),
    /// No data came for the idle limit.
    #[error("{0}")]
    Stalled(String),
}

/// A saved file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// Absolute path of the new file.
    pub path: PathBuf,
    /// Its name (`name (1).pdf` when `name.pdf` existed).
    pub file_name: String,
    pub size: u64,
}

/// The file name a response gives: `Content-Disposition`, else the last segment of its URL
/// (percent-decoded). Not yet made safe: see [`safe_file_name`].
pub fn response_name(resp: &reqwest::Response) -> Option<String> {
    resp.headers()
        .get("content-disposition")
        .and_then(|v| v.to_str().ok())
        .and_then(disposition_name)
        .or_else(|| {
            let last = resp.url().path_segments()?.next_back()?.to_owned();
            let decoded = percent_encoding::percent_decode_str(&last)
                .decode_utf8()
                .ok()?;
            Some(decoded.into_owned())
        })
        .filter(|n| !n.is_empty())
}

/// Stream `resp`'s body into a new file named `file_name` (already safe) in `dir` (created when
/// missing). The body goes to a private part file that gets its name only when complete; a
/// failure, a stall longer than `idle` or a cancellation leaves nothing behind, and an existing
/// file is never overwritten.
pub async fn save_body(
    mut resp: reqwest::Response,
    dir: &Path,
    file_name: &str,
    idle: Duration,
) -> Result<Saved, SaveError> {
    let io = |e: std::io::Error| SaveError::Io(format!("{}: {e}", dir.display()));
    tokio::fs::create_dir_all(dir).await.map_err(io)?;
    // dunce: a plain `C:\…` path on Windows instead of `\\?\C:\…` (same path elsewhere)
    let dir = dunce::simplified(&tokio::fs::canonicalize(dir).await.map_err(io)?).to_path_buf();
    let (mut file, partial) = create_part(&dir, file_name).map_err(io)?;
    let mut size = 0u64;
    loop {
        let chunk = match tokio::time::timeout(idle, resp.chunk()).await {
            Err(_) => {
                return Err(SaveError::Stalled(format!(
                    "{file_name}: no data for {idle:?}; the download was stopped"
                )));
            }
            Ok(chunk) => chunk.map_err(HttpError::from)?,
        };
        let Some(chunk) = chunk else { break };
        file.write_all(&chunk).await.map_err(io)?;
        size += chunk.len() as u64;
    }
    file.flush().await.map_err(io)?;
    drop(file);
    let path = publish(partial.path(), &dir, file_name).map_err(io)?;
    drop(partial);
    let file_name = path.file_name().map_or_else(
        || file_name.to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    Ok(Saved {
        path,
        file_name,
        size,
    })
}

/// Where a transfer outside the session (a download's file host, an upload's object store) may
/// go: `https` only, no user info in the URL, and no loopback, private, link-local or other
/// internal address. A site whose own origin is plain `http` or local (a test server) also allows
/// that scheme and local addresses. Host names are not resolved here, so a public name that
/// resolves to an internal address is not caught.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferPolicy {
    http: bool,
    local: bool,
}

/// At most this many redirects on a transfer, each checked against the policy.
const MAX_TRANSFER_REDIRECTS: usize = 5;

impl TransferPolicy {
    /// The policy for transfers of the site at `origin`.
    pub fn for_origin(origin: &url::Url) -> Self {
        Self {
            http: origin.scheme() == "http",
            local: origin.host().is_some_and(|h| is_local(&h)),
        }
    }

    /// `Ok` when a transfer may reach `url`; else why not (the URL without user info or query).
    pub fn check(&self, url: &url::Url) -> Result<(), String> {
        let shown = crate::client::safe_url(url);
        match url.scheme() {
            "https" => {}
            "http" if self.http => {}
            other => return Err(format!("{shown} is not an https address ({other})")),
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(format!("{shown} carries user info"));
        }
        let Some(host) = url.host() else {
            return Err(format!("{shown} has no host"));
        };
        if !self.local && is_local(&host) {
            return Err(format!("{shown} is a local or internal address"));
        }
        Ok(())
    }
}

/// `localhost`, and loopback, private, link-local, shared (100.64/10), unspecified, broadcast,
/// multicast and unique-local addresses.
fn is_local(host: &url::Host<&str>) -> bool {
    use std::net::{IpAddr, Ipv4Addr};
    let v4 = |ip: Ipv4Addr| {
        let [a, b, ..] = ip.octets();
        ip.is_loopback()
            || ip.is_private()
            || ip.is_link_local()
            || ip.is_unspecified()
            || ip.is_broadcast()
            || ip.is_multicast()
            || (a == 100 && (64..128).contains(&b))
            || a == 0
    };
    let ip = match host {
        url::Host::Domain(d) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            return d == "localhost" || d.ends_with(".localhost");
        }
        url::Host::Ipv4(ip) => IpAddr::V4(*ip),
        url::Host::Ipv6(ip) => IpAddr::V6(*ip),
    };
    match ip {
        IpAddr::V4(ip) => v4(ip),
        IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return v4(mapped);
            }
            let first = ip.segments()[0];
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
        }
    }
}

/// A client for transfers outside the session: no cookie store (no site cookie or token is ever
/// sent), the browser User-Agent, and at most a few redirects, each checked against `policy`.
pub fn transfer_client(policy: TransferPolicy) -> Result<reqwest::Client, HttpError> {
    let redirects = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_TRANSFER_REDIRECTS {
            return attempt.error("too many redirects");
        }
        match policy.check(attempt.url()) {
            Ok(()) => attempt.follow(),
            Err(why) => attempt.error(why),
        }
    });
    Ok(reqwest::Client::builder()
        .user_agent(crate::client::USER_AGENT)
        .redirect(redirects)
        .build()?)
}

/// When a [`progress_body`] was last read, so a stalled upload can be told from a slow one.
#[derive(Clone)]
pub struct Progress {
    start: Instant,
    last: Arc<AtomicU64>,
}

impl Progress {
    /// How long nothing was read.
    fn quiet(&self) -> Duration {
        let now = self.start.elapsed().as_millis() as u64;
        Duration::from_millis(now.saturating_sub(self.last.load(Ordering::Relaxed)))
    }
}

/// Reports the time of every read.
struct Watched<R> {
    inner: R,
    progress: Progress,
}

impl<R: AsyncRead + Unpin> AsyncRead for Watched<R> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let r = Pin::new(&mut this.inner).poll_read(cx, buf);
        if r.is_ready() {
            let now = this.progress.start.elapsed().as_millis() as u64;
            this.progress.last.store(now, Ordering::Relaxed);
        }
        r
    }
}

/// `file` as a streamed request body, and its [`Progress`] for [`send_idle`].
pub fn progress_body(file: tokio::fs::File) -> (reqwest::Body, Progress) {
    progress_reader(file)
}

/// Any reader (a file between a body's own head and tail, say) as a streamed request body, and
/// its [`Progress`] for [`send_idle`].
pub fn progress_reader<R>(reader: R) -> (reqwest::Body, Progress)
where
    R: AsyncRead + Send + Sync + Unpin + 'static,
{
    let progress = Progress {
        start: Instant::now(),
        last: Arc::new(AtomicU64::new(0)),
    };
    let reader = Watched {
        inner: reader,
        progress: progress.clone(),
    };
    let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(reader));
    (body, progress)
}

/// A local file as a write preview describes it: what is sent later must be exactly this file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFile {
    /// Absolute, without symlinks.
    pub abs: PathBuf,
    pub name: String,
    pub size: u64,
    /// Modification time in nanoseconds since the Unix epoch, as text (JSON numbers lose
    /// precision above 2^53).
    pub modified: String,
    /// `dev:ino` (Unix only).
    pub file_id: Option<String>,
}

/// Why a local file cannot be sent: refused (nothing was sent; the message says why) or an I/O
/// error while opening it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileProblem {
    Refused(String),
    Io(String),
}

/// A local file problem as the source's answer (nothing was sent).
pub fn refused<E: crate::SiteError>(p: FileProblem) -> E {
    match p {
        FileProblem::Refused(m) => E::refused(m),
        FileProblem::Io(m) => E::io(m),
    }
}

/// The file `abs` as `meta` describes it (from `stat` on the path or `fstat` on an open file).
fn describe(abs: PathBuf, meta: &std::fs::Metadata) -> Result<LocalFile, FileProblem> {
    if !meta.is_file() {
        return Err(FileProblem::Refused(format!(
            "{} is not a file",
            abs.display()
        )));
    }
    let name = abs
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| FileProblem::Refused(format!("{} has no file name", abs.display())))?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Ok(LocalFile {
        abs,
        name,
        size: meta.len(),
        modified: modified.to_string(),
        file_id: file_id(meta),
    })
}

#[cfg(unix)]
fn file_id(meta: &std::fs::Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    Some(format!("{}:{}", meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn file_id(_: &std::fs::Metadata) -> Option<String> {
    None
}

/// The file `path` leads to now (symlinks resolved).
pub fn local_file(path: &Path) -> Result<LocalFile, FileProblem> {
    let abs = dunce::canonicalize(path)
        .map_err(|e| FileProblem::Refused(format!("cannot read {}: {e}", path.display())))?;
    let meta = std::fs::metadata(&abs)
        .map_err(|e| FileProblem::Refused(format!("cannot read {}: {e}", abs.display())))?;
    describe(abs, &meta)
}

/// The file of a preview (`planned`), opened, when its path still leads to exactly that file:
/// the same path without symlinks, name, size, modification time and (Unix) device and inode,
/// both on the path and on the open handle (`fstat`), so what is streamed is what was checked.
/// `what` completes "nothing was …" (`uploaded`, `submitted`).
pub async fn open_unchanged(
    planned: &LocalFile,
    what: &str,
) -> Result<(tokio::fs::File, LocalFile), FileProblem> {
    let shown = planned.abs.display();
    let on_path = local_file(&planned.abs)?;
    if on_path.abs != planned.abs {
        return Err(FileProblem::Refused(format!(
            "{shown} now leads to {}; nothing was {what}",
            on_path.abs.display()
        )));
    }
    if on_path.name != planned.name {
        return Err(FileProblem::Refused(format!(
            "{shown} is called {} now, not {}; nothing was {what}",
            on_path.name, planned.name
        )));
    }
    let file = tokio::fs::File::open(&planned.abs)
        .await
        .map_err(|e| FileProblem::Io(format!("{shown}: {e}")))?;
    let meta = file
        .metadata()
        .await
        .map_err(|e| FileProblem::Io(format!("{shown}: {e}")))?;
    let opened = describe(on_path.abs.clone(), &meta)?;
    if opened != on_path || &opened != planned {
        return Err(FileProblem::Refused(format!(
            "{shown} changed since the preview; nothing was {what}"
        )));
    }
    Ok((file, opened))
}

/// Send `request`, abandoned when its body was not read and no answer came for `idle`.
pub async fn send_idle(
    request: reqwest::RequestBuilder,
    idle: Duration,
    progress: &Progress,
) -> Result<reqwest::Response, String> {
    let send = request.send();
    tokio::pin!(send);
    let tick = (idle / 4).max(Duration::from_millis(10));
    loop {
        tokio::select! {
            r = &mut send => return r.map_err(|e| HttpError::from(e).to_string()),
            () = tokio::time::sleep(tick) => {
                if progress.quiet() >= idle {
                    return Err(format!("no progress for {idle:?}"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disposition_names() {
        assert_eq!(
            disposition_name(
                r#"attachment; filename="werkstuk.pdf"; filename*=UTF-8''werk%20stuk%C3%A9.pdf"#
            )
            .as_deref(),
            Some("werk stuké.pdf")
        );
        assert_eq!(
            disposition_name(r#"attachment; filename="verslag v2.docx""#).as_deref(),
            Some("verslag v2.docx")
        );
        assert_eq!(disposition_name("inline"), None);
        assert_eq!(disposition_name(r#"attachment; filename="""#), None);
        // a quoted `;` and an escaped quote do not end the parameter
        assert_eq!(
            disposition_name(r#"attachment; filename="a;b.pdf""#).as_deref(),
            Some("a;b.pdf")
        );
        assert_eq!(
            disposition_name(r#"attachment; filename="say \"hi\"; x.txt""#).as_deref(),
            Some(r#"say "hi"; x.txt"#)
        );
        assert_eq!(
            disposition_name(r#"attachment; filename="x.pdf"; FILENAME*=UTF-8''a%3Bb.pdf"#)
                .as_deref(),
            Some("a;b.pdf")
        );
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_file_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_file_name(r"C:\Users\x\rapport.pdf"), "rapport.pdf");
        assert_eq!(
            safe_file_name("a<b>c:d\"e|f?g*h\u{7}.txt"),
            "a_b_c_d_e_f_g_h_.txt"
        );
        assert_eq!(safe_file_name(" .. "), "download");
        assert_eq!(safe_file_name(".bashrc"), "bashrc");
        assert_eq!(safe_file_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_file_name("com1"), "_com1");
        assert_eq!(safe_file_name("console.txt"), "console.txt");
        let long = format!("{}.pdf", "é".repeat(200));
        let short = safe_file_name(&long);
        assert!(
            short.len() <= MAX_NAME_BYTES && short.ends_with(".pdf"),
            "{short}"
        );
    }

    #[test]
    fn reserved_names_after_a_space_or_as_device_names() {
        assert_eq!(safe_file_name("CON .txt"), "_CON .txt");
        assert_eq!(safe_file_name("CONIN$"), "_CONIN$");
        assert_eq!(safe_file_name("conout$.log"), "_conout$.log");
        assert_eq!(safe_file_name("COM\u{b9}.txt"), "_COM\u{b9}.txt");
        assert_eq!(safe_file_name("lpt\u{b3}"), "_lpt\u{b3}");
        assert_eq!(safe_file_name("LPT9.doc"), "_LPT9.doc");
        assert_eq!(safe_file_name("COM10.txt"), "COM10.txt");
    }

    #[test]
    fn trailing_dots_and_spaces_go_after_truncation() {
        // the cut would leave "… " before ".pdf": that space is removed
        let name = format!("{} b.pdf", "a".repeat(175));
        assert_eq!(safe_file_name(&name), format!("{}.pdf", "a".repeat(175)));
    }

    #[test]
    fn a_part_file_is_private_and_removed_with_its_guard() {
        let dir = tempfile::tempdir().unwrap();
        let (file, partial) = create_part(dir.path(), "x.pdf").unwrap();
        drop(file);
        let path = partial.path().to_owned();
        assert!(path.starts_with(dir.path()));
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".x.pdf.part-")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        drop(partial);
        assert!(!path.exists());
    }

    #[test]
    fn publish_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let mut names = Vec::new();
        for (i, name) in ["x.pdf", "x.pdf", "x.pdf", "noext", "noext"]
            .iter()
            .enumerate()
        {
            let part = dir.path().join(format!(".part-{i}"));
            std::fs::write(&part, b"data").unwrap();
            let path = publish(&part, dir.path(), name).unwrap();
            std::fs::remove_file(&part).unwrap();
            names.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
        assert_eq!(
            names,
            ["x.pdf", "x (1).pdf", "x (2).pdf", "noext", "noext (1)"]
        );
    }

    #[test]
    fn the_fallback_moves_the_part_to_a_reserved_name() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join(".part");
        std::fs::write(&part, b"data").unwrap();
        let target = dir.path().join("x.pdf");
        publish_without_links(&part, &target, |a, b| std::fs::rename(a, b)).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"data");
        assert!(!part.exists());
    }

    #[test]
    fn the_fallback_never_touches_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join(".part");
        std::fs::write(&part, b"new").unwrap();
        let target = dir.path().join("x.pdf");
        std::fs::write(&target, b"mine").unwrap();
        let err = publish_without_links(&part, &target, |a, b| std::fs::rename(a, b)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&target).unwrap(), b"mine");
        assert!(part.exists());
    }

    #[test]
    fn the_fallback_copies_when_the_rename_fails() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join(".part");
        std::fs::write(&part, b"data").unwrap();
        let target = dir.path().join("x.pdf");
        publish_without_links(&part, &target, |_, _| Err(std::io::Error::other("no"))).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"data");
        assert!(!part.exists());
    }

    #[test]
    fn the_fallback_cleans_up_when_everything_fails() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join(".missing");
        let target = dir.path().join("x.pdf");
        publish_without_links(&part, &target, |_, _| Err(std::io::Error::other("no"))).unwrap_err();
        assert!(!target.exists());
    }

    #[test]
    fn transfers_go_to_public_https_hosts_only() {
        let prod = TransferPolicy::for_origin(&"https://ans.app/".parse().unwrap());
        let ok = |u: &str| prod.check(&u.parse().unwrap());
        assert_eq!(ok("https://x.objectstore.eu/ans/a.pdf"), Ok(()));
        for bad in [
            "http://x.objectstore.eu/a.pdf",
            "ftp://x.objectstore.eu/a.pdf",
            "https://user:secret@x.objectstore.eu/a.pdf",
            "https://127.0.0.1/a",
            "https://localhost/a",
            "https://foo.localhost./a",
            "https://10.1.2.3/a",
            "https://172.16.0.1/a",
            "https://192.168.1.1/a",
            "https://169.254.169.254/latest/meta-data",
            "https://100.64.0.1/a",
            "https://0.0.0.0/a",
            "https://[::1]/a",
            "https://[fd00::1]/a",
            "https://[fe80::1]/a",
            "https://[::ffff:127.0.0.1]/a",
        ] {
            let e = ok(bad).unwrap_err();
            assert!(!e.contains("secret"), "{bad}: {e}");
        }
        // a test server on loopback http allows its own kind of address, never user info
        let test = TransferPolicy::for_origin(&"http://127.0.0.1:4000/".parse().unwrap());
        assert_eq!(
            test.check(&"http://127.0.0.1:5000/a".parse().unwrap()),
            Ok(())
        );
        assert!(test.check(&"ftp://127.0.0.1/a".parse().unwrap()).is_err());
        assert!(
            test.check(&"http://u:p@127.0.0.1/a".parse().unwrap())
                .is_err()
        );
    }

    #[tokio::test]
    async fn a_previewed_file_must_be_unchanged_when_it_is_sent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("verslag.pdf");
        std::fs::write(&path, b"abc").unwrap();
        let planned = local_file(&path).unwrap();
        assert_eq!(planned.name, "verslag.pdf");
        assert_eq!(planned.size, 3);
        let (_, opened) = open_unchanged(&planned, "submitted").await.unwrap();
        assert_eq!(opened, planned);

        std::fs::write(&path, b"abcd").unwrap();
        let e = open_unchanged(&planned, "submitted").await.unwrap_err();
        assert!(
            matches!(&e, FileProblem::Refused(m) if m.ends_with("changed since the preview; nothing was submitted")),
            "{e:?}"
        );
        assert!(matches!(
            local_file(dir.path()),
            Err(FileProblem::Refused(m)) if m.ends_with("is not a file")
        ));
    }
}
