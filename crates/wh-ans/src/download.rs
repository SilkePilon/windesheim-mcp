//! Downloading a file (`/uploads/{id}/download`, which redirects to a signed object store URL) to a
//! directory the caller chooses: streamed to disk, with a safe file name, never overwriting.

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
const MAX_NAME_BYTES: usize = 180;

/// `<state_dir>/downloads`, used when the caller names no directory.
pub fn default_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("downloads")
}

/// The file name from a `Content-Disposition` header: `filename*=UTF-8''…` (percent-encoded)
/// wins over `filename="…"`.
pub fn disposition_name(header: &str) -> Option<String> {
    let mut plain = None;
    for part in header.split(';').map(str::trim) {
        if let Some(v) = part.strip_prefix("filename*=") {
            let encoded = v.split_once("''").map_or(v, |(_, rest)| rest);
            if let Ok(name) = percent_encoding::percent_decode_str(encoded).decode_utf8() {
                return Some(name.into_owned());
            }
        } else if let Some(v) = part.strip_prefix("filename=") {
            plain = Some(v.trim_matches('"').replace("\\\"", "\""));
        }
    }
    plain.filter(|n| !n.is_empty())
}

/// A name that is safe as a file name on every OS: the last path component, without control and
/// reserved characters, not empty, not a reserved Windows device name, at most 180 bytes (the
/// extension is kept).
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
    let stem = name.split('.').next().unwrap_or_default().to_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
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
        name = format!("{}{ext}", &base[..cut]);
    }
    name
}

/// `name`, or `name (1)`, `name (2)`, … before the extension: the first that does not exist yet,
/// created atomically (`create_new`), so nothing is ever overwritten.
async fn create_unique(dir: &Path, name: &str) -> std::io::Result<(tokio::fs::File, PathBuf)> {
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
        match tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
            .await
        {
            Ok(file) => return Ok((file, candidate)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other(format!(
        "no free file name for {name}"
    )))
}

impl<S: SecretStore + 'static> AnsClient<S> {
    /// Download upload `upload_id` (from `ans_result`'s uploads or files) into `dir` (created
    /// when missing). The file gets Ans' own name, made safe, with ` (1)`… when it exists.
    pub async fn download(&self, upload_id: u64, dir: &Path) -> Outcome<Downloaded> {
        self.read(move |site| async move {
            let url = ans_url(&site, &format!("/uploads/{upload_id}/download"))?;
            let mut resp = site
                .http
                .client()
                .get(url)
                .timeout(DOWNLOAD_TIMEOUT)
                .send()
                .await
                .map_err(HttpError::from)?;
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
            let (mut file, path) = match create_unique(dir, &file_name).await {
                Ok(created) => created,
                Err(e) => return Ok(Err(io(e))),
            };
            let mut size = 0u64;
            let copied: Result<(), Result<SessionError, AnsError>> = async {
                while let Some(chunk) = resp
                    .chunk()
                    .await
                    .map_err(|e| Ok(SessionError::Http(HttpError::from(e))))?
                {
                    file.write_all(&chunk).await.map_err(|e| Err(io(e)))?;
                    size += chunk.len() as u64;
                }
                file.flush().await.map_err(|e| Err(io(e)))
            }
            .await;
            if let Err(e) = copied {
                drop(file);
                let _ = tokio::fs::remove_file(&path).await;
                return match e {
                    Ok(session) => Err(session),
                    Err(ans) => Ok(Err(ans)),
                };
            }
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

    #[tokio::test]
    async fn unique_names_never_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let (_, a) = create_unique(dir.path(), "x.pdf").await.unwrap();
        let (_, b) = create_unique(dir.path(), "x.pdf").await.unwrap();
        let (_, c) = create_unique(dir.path(), "x.pdf").await.unwrap();
        let (_, d) = create_unique(dir.path(), "noext").await.unwrap();
        let (_, e) = create_unique(dir.path(), "noext").await.unwrap();
        let names: Vec<String> = [a, b, c, d, e]
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            ["x.pdf", "x (1).pdf", "x (2).pdf", "noext", "noext (1)"]
        );
    }
}
