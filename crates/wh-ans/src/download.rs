//! Downloading a file (`/uploads/{id}/download`, which redirects to a signed object store URL) to a
//! directory the caller chooses. The body is streamed into a temporary file that is renamed to a
//! safe name only when it is complete, so a failed or cancelled download leaves nothing behind and
//! nothing is ever overwritten.

use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use wh_http::{HttpError, Page, safe_url};
use wh_session::{SecretStore, SessionError};

use crate::client::{AnsClient, Outcome, ans_url};
use crate::error::AnsError;
use crate::model::Downloaded;

/// A large file over a slow connection: the client's 30 s default is far too short.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(3600);
/// The longest wait for the next chunk: a stalled stream ends, which releases the session lock.
pub(crate) const TRANSFER_IDLE: Duration = Duration::from_secs(60);
const MAX_NAME_BYTES: usize = 180;

/// `<state_dir>/downloads`, used when the caller names no directory.
pub fn default_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("downloads")
}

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
fn create_part(dir: &Path, name: &str) -> std::io::Result<(tokio::fs::File, Partial)> {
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
fn publish(part: &Path, dir: &Path, name: &str) -> std::io::Result<PathBuf> {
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
struct Partial(Option<PathBuf>);

impl Partial {
    /// The temporary file.
    fn path(&self) -> &Path {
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

impl<S: SecretStore + 'static> AnsClient<S> {
    /// Download upload `upload_id` (from `ans_result`'s uploads or files) into `dir` (created
    /// when missing; the returned path is absolute). The file gets Ans' own name, made safe, with
    /// ` (1)`… when it exists.
    pub async fn download(&self, upload_id: u64, dir: &Path) -> Outcome<Downloaded> {
        let idle = self.transfer_idle;
        self.read(move |site| async move {
            let url = match ans_url(&site, &format!("/uploads/{upload_id}/download")) {
                Ok(url) => url,
                Err(e) => return Ok(Err(e)),
            };
            let request = site.http.client().get(url).timeout(DOWNLOAD_TIMEOUT);
            let mut resp = match tokio::time::timeout(idle, request.send()).await {
                Ok(resp) => resp.map_err(HttpError::from)?,
                Err(_) => {
                    return Ok(Err(AnsError::Io(format!(
                        "upload {upload_id}: no answer for {idle:?}; the download was stopped"
                    ))));
                }
            };
            let landed = Page {
                url: resp.url().clone(),
                status: resp.status().as_u16(),
                body: String::new(),
            };
            if site.signed_out(&landed) {
                return Err(SessionError::SignedOut);
            }
            match landed.status {
                200..=299 => {}
                404 => return Ok(Err(AnsError::NotFound(format!("upload {upload_id}")))),
                status => {
                    return Ok(Err(AnsError::Upstream {
                        status,
                        url: safe_url(&landed.url),
                    }));
                }
            }
            let header = |name: &str| {
                resp.headers()
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned)
            };
            let content_type = header("content-type");
            let name = header("content-disposition")
                .as_deref()
                .and_then(disposition_name)
                .or_else(|| {
                    let last = landed.url.path_segments()?.next_back()?.to_owned();
                    let decoded = percent_encoding::percent_decode_str(&last)
                        .decode_utf8()
                        .ok()?;
                    Some(decoded.into_owned())
                })
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| format!("upload-{upload_id}"));
            let file_name = safe_file_name(&name);
            let io = |e: std::io::Error| AnsError::Io(format!("{}: {e}", dir.display()));
            if let Err(e) = tokio::fs::create_dir_all(dir).await {
                return Ok(Err(io(e)));
            }
            let dir = match tokio::fs::canonicalize(dir).await {
                Ok(dir) => dir,
                Err(e) => return Ok(Err(io(e))),
            };
            let (mut file, partial) = match create_part(&dir, &file_name) {
                Ok(created) => created,
                Err(e) => return Ok(Err(io(e))),
            };
            let mut size = 0u64;
            let copied: Result<(), Result<SessionError, AnsError>> = async {
                loop {
                    let chunk = match tokio::time::timeout(idle, resp.chunk()).await {
                        Err(_) => {
                            return Err(Err(AnsError::Io(format!(
                                "{file_name}: no data for {idle:?}; the download was stopped"
                            ))));
                        }
                        Ok(chunk) => {
                            chunk.map_err(|e| Ok(SessionError::Http(HttpError::from(e))))?
                        }
                    };
                    let Some(chunk) = chunk else { break };
                    file.write_all(&chunk).await.map_err(|e| Err(io(e)))?;
                    size += chunk.len() as u64;
                }
                file.flush().await.map_err(|e| Err(io(e)))
            }
            .await;
            if let Err(e) = copied {
                drop(file);
                return match e {
                    Ok(session) => Err(session),
                    Err(ans) => Ok(Err(ans)),
                };
            }
            drop(file);
            let path = match publish(partial.path(), &dir, &file_name) {
                Ok(path) => path,
                Err(e) => return Ok(Err(io(e))),
            };
            drop(partial);
            let file_name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or(file_name);
            Ok(Ok(Downloaded {
                upload_id,
                path: path.to_string_lossy().into_owned(),
                file_name,
                size_bytes: size,
                content_type,
            }))
        })
        .await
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
}
