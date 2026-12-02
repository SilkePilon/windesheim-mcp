//! Upload and submit, the way Ans' own uploads page does it (its Dropzone script):
//!
//! 1. The uploads page has a signed OpenStack Swift form post to the object store
//!    (`form[data-js-dropzone]`) and Ans' CSRF token (`<meta name="csrf-token">`).
//! 2. The file goes to the object store as `multipart/form-data`: the form's hidden fields in
//!    document order, then `file`, named `<upload time>/<name without diacritics>`.
//! 3. `POST /uploads` tells Ans about it: `upload[assignment_id|result_id|type]` (the form's
//!    `data-params`), `upload[bucket|file_name|key|file_size|file_content_type]` and `uuid`, with
//!    `X-CSRF-Token` and `X-Requested-With`, like Rails UJS.
//! 4. The uploads page is read again: the new file must be listed.
//!
//! Submitting posts the page's `…/ready` form with its own `authenticity_token`, then reads the
//! page again: it must show `Ingeleverd`.
//!
//! Previews (`plan_*`) only read. An upload holds the session lock only for its Ans steps: step 1
//! is a read (`with_session`), step 2 goes to the object store outside the lock with a client
//! without cookies (the form's own signature authorises it; the action must pass
//! [`TransferPolicy`]), and steps 3 and 4 run once ([`SessionManager::with_session_once`]). A
//! failure before step 3 sent nothing to Ans and is [`AnsError::Refused`] (trying again is safe);
//! any failure from step 3 on is [`AnsError::Unconfirmed`]. A submit runs once as a whole: when
//! Ans had ended the session, the session is renewed and the write is not repeated.
//!
//! [`SessionManager::with_session_once`]: wh_session::SessionManager::with_session_once

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::multipart::{Form, Part};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use url::Url;
use wh_http::files::{TransferPolicy, progress_body, send_idle, transfer_client};
use wh_http::{HttpError, Page};
use wh_session::{Renewal, SecretStore, SessionError, Site, most};

use crate::client::{AnsClient, Answer, Outcome, Step, ans_try, ans_url, checked, get};
use crate::error::AnsError;
use crate::model::{
    Dropzone, Secret, SubmitDone, SubmitPlan, Upload, UploadDone, UploadPlan, UploadState,
    UploadsPage,
};
use crate::{parse, when};

/// Ans' own Dropzone allows an hour per upload.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(3600);
/// What Rails UJS sends for `dataType: "script"`.
const ACCEPT_SCRIPT: &str = "text/javascript, application/javascript, application/ecmascript, application/x-ecmascript, */*; q=0.01";

/// The name Dropzone gives the object: diacritics removed (NFKD without combining marks) and,
/// when the form asks for it, the upload time in front (`2026-12-01T08:14:18.123Z/verslag.pdf`).
pub fn object_file_name(name: &str, with_timestamp: bool, unix_millis: u64) -> String {
    let plain: String = name.nfkd().filter(|c| !is_combining_mark(*c)).collect();
    if with_timestamp {
        format!("{}/{plain}", when::utc_millis(unix_millis))
    } else {
        plain
    }
}

/// The object key Ans records: the form action's path without the leading `/` and the
/// `<bucket>/` prefix, plus the object's file name. `None` when the path does not start with the
/// bucket (Ans' script would then cut the bucket from the middle of the path: not guessed at).
pub fn object_key(action: &str, bucket: &str, object_name: &str) -> Option<String> {
    let url = Url::parse(action).ok()?;
    let path = url.path().trim_start_matches('/');
    let rest = path.strip_prefix(&format!("{bucket}/"))?;
    Some(format!("{rest}{object_name}"))
}

/// A random UUID v4, like Dropzone's `file.upload.uuid`.
fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    rand::fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// What the preview and the upload know about the local file.
#[derive(Debug, PartialEq, Eq)]
struct LocalFile {
    /// Absolute, without symlinks.
    abs: PathBuf,
    name: String,
    size: u64,
    /// Modification time in nanoseconds since the Unix epoch, as text (JSON numbers lose
    /// precision above 2^53).
    modified: String,
    /// `dev:ino` (Unix only).
    file_id: Option<String>,
}

/// The file `abs` as `meta` describes it (from `stat` on the path or `fstat` on an open file).
fn describe(abs: PathBuf, meta: &std::fs::Metadata) -> Result<LocalFile, AnsError> {
    if !meta.is_file() {
        return Err(AnsError::Refused(format!(
            "{} is not a file",
            abs.display()
        )));
    }
    let name = abs
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| AnsError::Refused(format!("{} has no file name", abs.display())))?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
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
fn local_file(path: &Path) -> Result<LocalFile, AnsError> {
    let abs = std::fs::canonicalize(path)
        .map_err(|e| AnsError::Refused(format!("cannot read {}: {e}", path.display())))?;
    let meta = std::fs::metadata(&abs)
        .map_err(|e| AnsError::Refused(format!("cannot read {}: {e}", abs.display())))?;
    describe(abs, &meta)
}

/// The file of `plan`, opened, when the path still leads to exactly the file of the preview: the
/// same path without symlinks, name, size, modification time and (Unix) device and inode, both on
/// the path and on the open handle (`fstat`), so what is streamed is what was checked.
async fn open_planned(plan: &UploadPlan) -> Result<(tokio::fs::File, LocalFile), AnsError> {
    let on_path = local_file(Path::new(&plan.path))?;
    let changed = || {
        AnsError::Refused(format!(
            "{} changed since the preview; nothing was uploaded",
            plan.path
        ))
    };
    if on_path.abs != Path::new(&plan.path) {
        return Err(AnsError::Refused(format!(
            "{} now leads to {}; nothing was uploaded",
            plan.path,
            on_path.abs.display()
        )));
    }
    if on_path.name != plan.file_name {
        return Err(AnsError::Refused(format!(
            "{} is called {} now, not {}; nothing was uploaded",
            plan.path, on_path.name, plan.file_name
        )));
    }
    let file = tokio::fs::File::open(&plan.path)
        .await
        .map_err(|e| AnsError::Io(format!("{}: {e}", plan.path)))?;
    let meta = file
        .metadata()
        .await
        .map_err(|e| AnsError::Io(format!("{}: {e}", plan.path)))?;
    let opened = describe(on_path.abs.clone(), &meta)?;
    if opened != on_path
        || opened.size != plan.size_bytes
        || opened.modified != plan.modified
        || opened.file_id != plan.file_id
    {
        return Err(changed());
    }
    Ok((file, opened))
}

/// `fut` with a limit on the wait.
async fn timed<T>(
    idle: Duration,
    fut: impl Future<Output = Result<T, SessionError>>,
) -> Result<T, SessionError> {
    match tokio::time::timeout(idle, fut).await {
        Ok(r) => r,
        Err(_) => Err(SessionError::Io(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("no answer for {idle:?}"),
        ))),
    }
}

/// What is left of a short error body of the object store: one line, at most 200 characters.
fn short_body(body: &str) -> String {
    let one: String = body
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out: String = one.chars().take(200).collect();
    if one.chars().count() > 200 {
        out.push('…');
    }
    out
}

const AFTER_STORE: &str = "the file is in the object store, but Ans may or may not have registered it; check `ans_result` before uploading again";
const AFTER_SUBMIT: &str = "the submit request may have been sent, but it could not be confirmed; check `ans_result` before trying again";

/// After the first write request of an action nothing may be reported as "run it again": every
/// failure of a later step (also a sign-out) becomes [`AnsError::Unconfirmed`] naming `what`.
fn after_write<T>(step: Step<T>, what: &str) -> Step<T> {
    let cause = match step {
        Ok(Ok(v)) => return Ok(Ok(v)),
        Ok(Err(AnsError::Unconfirmed(m))) => return Ok(Err(AnsError::Unconfirmed(m))),
        Ok(Err(e)) => e.to_string(),
        Err(SessionError::SignedOut) => "Ans ended the session".to_owned(),
        Err(e) => e.to_string(),
    };
    Ok(Err(AnsError::Unconfirmed(format!("{what}: {cause}"))))
}

/// The upload form's action must be a transfer target ([`TransferPolicy`] of Ans' origin):
/// https (or the test server's scheme), no user info, no internal address.
fn check_action(action: &str, ans: &Url) -> Result<Url, AnsError> {
    let url = Url::parse(action).map_err(|_| AnsError::SiteChanged {
        page: "uploads",
        detail: "the upload form's action is not a URL".into(),
        url: String::new(),
        dump: None,
    })?;
    TransferPolicy::for_origin(ans).check(&url).map_err(|why| {
        AnsError::Refused(format!(
            "Ans' upload form posts to {why}; nothing was uploaded"
        ))
    })?;
    Ok(url)
}

/// The page's upload form, when an upload of `name` (`size` bytes) is possible.
fn upload_form<'p>(
    page: &'p UploadsPage,
    name: &str,
    size: u64,
    ans: &Url,
) -> Result<&'p Dropzone, AnsError> {
    if page.state == UploadState::Submitted {
        return Err(AnsError::Refused(format!(
            "\"{}\" is already submitted; Ans takes no more files",
            page.title
        )));
    }
    let dz = page.dropzone.as_ref().ok_or_else(|| {
        AnsError::Refused(format!("Ans shows no upload button for \"{}\"", page.title))
    })?;
    if name.contains(['"', '\\', '\r', '\n']) {
        return Err(AnsError::Refused(format!(
            "the file name {name:?} contains a quote, backslash or line break; rename the file first"
        )));
    }
    let ext = name.rfind('.').map(|i| name[i..].to_lowercase());
    if let Some(ext) = ext.filter(|e| dz.blocked_extensions.contains(e)) {
        return Err(AnsError::Refused(format!(
            "Ans does not accept {ext} files"
        )));
    }
    if let Some(limit) = dz.size_limit_mb
        && size > limit.saturating_mul(1024 * 1024)
    {
        return Err(AnsError::Refused(format!(
            "the file is {size} bytes; Ans accepts at most {limit} MiB"
        )));
    }
    check_action(&dz.action, ans)?;
    Ok(dz)
}

/// What `ans_submit` needs on the page: open, at least one file, the button enabled.
fn submit_form(page: &UploadsPage) -> Result<&crate::model::ReadyForm, AnsError> {
    if page.state == UploadState::Submitted {
        return Err(AnsError::Refused(format!(
            "\"{}\" is already submitted",
            page.title
        )));
    }
    if page.uploads.is_empty() {
        return Err(AnsError::Refused(format!(
            "\"{}\" has no uploaded file yet: upload one with `ans_upload` first",
            page.title
        )));
    }
    let ready = page.ready.as_ref().ok_or_else(|| {
        AnsError::Refused(format!("Ans shows no submit button for \"{}\"", page.title))
    })?;
    if !ready.enabled {
        return Err(AnsError::Refused(format!(
            "Ans shows the submit button of \"{}\" disabled",
            page.title
        )));
    }
    Ok(ready)
}

/// What an upload needs from the uploads page (read under the session lock).
struct Prepared {
    /// The object store's form post: the checked action and the hidden fields.
    action: Url,
    fields: Vec<(String, Secret)>,
    object_name: String,
    mime: String,
    bucket: String,
    key: String,
    /// `data-params`, sent as `upload[…]`.
    params: Vec<(String, String)>,
    /// Where Ans is told about the file (checked to be on Ans).
    target: Url,
    /// Where the object store transfer may go (from Ans' origin).
    policy: TransferPolicy,
    csrf: Secret,
    /// The files on the page before the upload.
    before: Vec<Upload>,
}

impl Prepared {
    /// The fields of `POST /uploads`, like Ans' script.
    fn notice(&self, name: &str, size: u64) -> Vec<(String, String)> {
        let mut fields: Vec<(String, String)> = self
            .params
            .iter()
            .map(|(k, v)| (format!("upload[{k}]"), v.clone()))
            .collect();
        fields.extend([
            ("upload[bucket]".to_owned(), self.bucket.clone()),
            ("upload[file_name]".to_owned(), name.to_owned()),
            ("upload[key]".to_owned(), self.key.clone()),
            ("upload[file_size]".to_owned(), size.to_string()),
            ("upload[file_content_type]".to_owned(), self.mime.clone()),
            ("uuid".to_owned(), uuid_v4()),
        ]);
        fields
    }
}

/// Everything step 2 and 3 need, when an upload of `name` (`size` bytes) is possible.
fn prepare(page: UploadsPage, name: &str, size: u64, site: &Site) -> Result<Prepared, AnsError> {
    let dz = upload_form(&page, name, size, &site.origin())?;
    // checked by `upload_form`; parsed here
    let action = check_action(&dz.action, &site.origin())?;
    // the parser requires the token with an upload form
    let csrf = page.csrf_token.clone().unwrap_or(Secret(String::new()));
    let bucket = dz.field("bucket").unwrap_or_default().to_owned();
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let object_name = object_file_name(name, dz.with_timestamp, millis);
    let Some(key) = object_key(&dz.action, &bucket, &object_name) else {
        return Err(AnsError::SiteChanged {
            page: "uploads",
            detail: "the upload form's action does not start with its bucket".into(),
            url: String::new(),
            dump: None,
        });
    };
    let mime = mime_guess::from_path(name)
        .first_raw()
        .unwrap_or("")
        .to_owned();
    // where Ans is told about the file: checked before anything is sent
    let target = ans_url(site, dz.upload_url.as_deref().unwrap_or("/uploads"))?;
    Ok(Prepared {
        action,
        fields: dz.fields.clone(),
        object_name,
        mime,
        bucket,
        key,
        params: dz.params.clone(),
        target,
        policy: TransferPolicy::for_origin(&site.origin()),
        csrf,
        before: page.uploads,
    })
}

/// Step 2: the file to the object store, streamed from the checked handle by a client without
/// cookies. Nothing was registered with Ans yet, so every failure is a refusal.
async fn store(
    prep: &Prepared,
    file: tokio::fs::File,
    name: &str,
    size: u64,
    idle: Duration,
) -> Result<(), AnsError> {
    let refused = |why: String| {
        AnsError::Refused(format!(
            "{why}; nothing was registered with Ans, so trying again is safe"
        ))
    };
    let (body, progress) = progress_body(file);
    let mime = if prep.mime.is_empty() {
        "application/octet-stream"
    } else {
        prep.mime.as_str()
    };
    let part = Part::stream_with_length(body, size)
        .file_name(prep.object_name.clone())
        .mime_str(mime)
        .map_err(|e| refused(format!("{name}: {}", HttpError::from(e))))?;
    let mut form = Form::new();
    for (field, value) in &prep.fields {
        form = form.text(field.clone(), value.0.clone());
    }
    let form = form.part("file", part);
    // a redirect of the object store is checked like the action
    let client = transfer_client(prep.policy)
        .map_err(|e| refused(format!("the upload could not start ({e})")))?;
    let request = client
        .post(prep.action.clone())
        .multipart(form)
        .timeout(UPLOAD_TIMEOUT);
    let stored = send_idle(request, idle, &progress)
        .await
        .map_err(|e| refused(format!("the upload to the object store failed ({e})")))?;
    if !stored.status().is_success() {
        let status = stored.status().as_u16();
        let text = tokio::time::timeout(idle, stored.text())
            .await
            .ok()
            .and_then(Result::ok)
            .map(|b| short_body(&b))
            .unwrap_or_default();
        return Err(refused(format!(
            "the object store refused the file (HTTP {status}{}{text})",
            if text.is_empty() { "" } else { ": " }
        )));
    }
    Ok(())
}

async fn into_page(resp: reqwest::Response) -> Result<Page, SessionError> {
    let url = resp.url().clone();
    let status = resp.status().as_u16();
    let body = resp.text().await.map_err(HttpError::from)?;
    Ok(Page { url, status, body })
}

impl<S: SecretStore + 'static> AnsClient<S> {
    /// The assignment's uploads page, reached through Ans' routing link.
    async fn uploads_page(&self, site: &Site, assignment_id: u64) -> Step<UploadsPage> {
        let page = ans_try!(get(site, &format!("/routing/assignments/{assignment_id}")).await?);
        if !page.url.path().ends_with("/uploads") {
            return Ok(Err(AnsError::Refused(format!(
                "assignment {assignment_id} has no uploads page (Ans opens {})",
                page.url.path()
            ))));
        }
        Ok(self.parsed(&page, parse::uploads(&page.body)))
    }

    /// Preview of an upload: checks the file and the assignment, sends nothing.
    pub async fn plan_upload(&self, assignment_id: u64, path: &Path) -> Outcome<UploadPlan> {
        let file = match local_file(path) {
            Ok(file) => file,
            Err(e) => {
                return Ok(Answer {
                    result: Err(e),
                    renewal: Renewal::None,
                });
            }
        };
        let file = &file;
        self.read(move |site| async move {
            let page = ans_try!(self.uploads_page(&site, assignment_id).await?);
            let dz = ans_try!(upload_form(&page, &file.name, file.size, &site.origin()));
            let single_file = dz.multiple == Some(false);
            Ok(Ok(UploadPlan {
                assignment_id,
                title: page.title,
                course: page.course,
                path: file.abs.to_string_lossy().into_owned(),
                file_name: file.name.clone(),
                size_bytes: file.size,
                modified: file.modified.clone(),
                file_id: file.file_id.clone(),
                existing: page.uploads,
                single_file,
            }))
        })
        .await
    }

    /// Upload the file of `plan` (see the module docs). The file must be unchanged since the
    /// preview.
    pub async fn upload(&self, plan: &UploadPlan) -> Outcome<UploadDone> {
        let idle = self.transfer_idle;
        // the file is described by the open handle, not by what the plan claims
        let (file, local) = match open_planned(plan).await {
            Ok(opened) => opened,
            Err(e) => {
                return Ok(Answer {
                    result: Err(e),
                    renewal: Renewal::None,
                });
            }
        };
        let (name, size) = (local.name.as_str(), local.size);

        // 1. under the lock (a read): the page, its signed form and where Ans is told
        let prepared = self
            .read(move |site| async move {
                let page = ans_try!(self.uploads_page(&site, plan.assignment_id).await?);
                Ok(prepare(page, name, size, &site))
            })
            .await?;
        let mut renewal = prepared.renewal;
        let prep = match prepared.result {
            Ok(prep) => prep,
            Err(e) => {
                return Ok(Answer {
                    result: Err(e),
                    renewal,
                });
            }
        };

        // 2. outside the lock, without cookies: the object store
        if let Err(e) = store(&prep, file, name, size, idle).await {
            return Ok(Answer {
                result: Err(e),
                renewal,
            });
        }

        // 3 and 4, once: from here on the outcome is only ever "unconfirmed" or done
        let prep = &prep;
        let told = self
            .write(move |site| async move {
                let step = async {
                    let fields = prep.notice(name, size);
                    let sent = site
                        .http
                        .client()
                        .post(prep.target.clone())
                        .header("X-CSRF-Token", prep.csrf.0.clone())
                        .header("X-Requested-With", "XMLHttpRequest")
                        .header("Accept", ACCEPT_SCRIPT)
                        .form(&fields)
                        .send();
                    let resp = timed(idle, async {
                        sent.await.map_err(|e| HttpError::from(e).into())
                    })
                    .await?;
                    let answer = timed(idle, into_page(resp)).await?;
                    ans_try!(checked(&site, answer)?);

                    let after = ans_try!(self.uploads_page(&site, plan.assignment_id).await?);
                    let new = after.uploads.iter().find(|u| {
                        u.name == name && !prep.before.iter().any(|p| p.upload_id == u.upload_id)
                    });
                    Ok(match new {
                        Some(upload) => Ok(UploadDone {
                            upload: upload.clone(),
                            uploads: after.uploads.clone(),
                        }),
                        None => Err(AnsError::Unconfirmed(format!(
                            "the file is in the object store and Ans answered the notice, but \
                             its uploads page does not list {name}; check `ans_result` before \
                             uploading again"
                        ))),
                    })
                }
                .await;
                after_write(step, AFTER_STORE)
            })
            .await;
        match told {
            Ok(answer) => Ok(Answer {
                result: answer.result,
                renewal: most(renewal, answer.renewal),
            }),
            // the session step failed before or around the notice: still unconfirmed
            Err(e) => {
                renewal = most(renewal, e.renewal());
                let cause = match e.root() {
                    SessionError::SignedOut | SessionError::SessionRenewed => {
                        "Ans ended the session".to_owned()
                    }
                    _ => e.to_string(),
                };
                Ok(Answer {
                    result: Err(AnsError::Unconfirmed(format!("{AFTER_STORE}: {cause}"))),
                    renewal,
                })
            }
        }
    }

    /// Preview of a submit: the files that would be submitted; sends nothing.
    pub async fn plan_submit(&self, assignment_id: u64) -> Outcome<SubmitPlan> {
        self.read(move |site| async move {
            let page = ans_try!(self.uploads_page(&site, assignment_id).await?);
            ans_try!(submit_form(&page));
            Ok(Ok(SubmitPlan {
                assignment_id,
                title: page.title,
                course: page.course,
                uploads: page.uploads,
            }))
        })
        .await
    }

    /// Submit the assignment of `plan` (once; definitive in Ans). The files on Ans must be
    /// exactly those of the preview.
    pub async fn submit(&self, plan: &SubmitPlan) -> Outcome<SubmitDone> {
        let idle = self.transfer_idle;
        self.write(move |site| async move {
            let page = ans_try!(self.uploads_page(&site, plan.assignment_id).await?);
            let ready = ans_try!(submit_form(&page));
            let now = SubmitPlan {
                assignment_id: plan.assignment_id,
                title: page.title.clone(),
                course: page.course.clone(),
                uploads: page.uploads.clone(),
            };
            if now.fingerprint() != plan.fingerprint() {
                return Ok(Err(AnsError::Refused(
                    "the files on Ans changed since the preview; nothing was submitted".into(),
                )));
            }
            let target = ans_try!(ans_url(&site, &ready.action));
            let token = ready.token.0.clone();
            let rest = async {
                let fields = [("authenticity_token".to_owned(), token)];
                let answer = timed(idle, async {
                    site.http
                        .post_form(&target, &fields)
                        .await
                        .map_err(SessionError::from)
                })
                .await?;
                ans_try!(checked(&site, answer)?);
                let after = ans_try!(self.uploads_page(&site, plan.assignment_id).await?);
                Ok(if after.state == UploadState::Submitted {
                    Ok(SubmitDone {
                        assignment_id: plan.assignment_id,
                        title: after.title,
                        uploads: after.uploads,
                    })
                } else {
                    Err(AnsError::Unconfirmed(format!(
                        "the submit request was answered, but Ans' page does not show \"{}\" as \
                         submitted; check `ans_result` before trying again",
                        plan.title
                    )))
                })
            }
            .await;
            after_write(rest, AFTER_SUBMIT)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_names_like_dropzone() {
        assert_eq!(
            object_file_name("Café verslag.pdf", true, 1_796_112_858_123),
            "2026-12-01T08:14:18.123Z/Cafe verslag.pdf"
        );
        assert_eq!(object_file_name("naïef.docx", false, 0), "naief.docx");
    }

    #[test]
    fn object_keys_like_dropzone() {
        assert_eq!(
            object_key(
                "https://x.objectstore.eu/ans/178-716245-1947976/00000000-0000-4000-8000-000000000001/",
                "ans",
                "2026-12-01T08:14:18.123Z/verslag.pdf"
            )
            .as_deref(),
            Some(
                "178-716245-1947976/00000000-0000-4000-8000-000000000001/2026-12-01T08:14:18.123Z/verslag.pdf"
            )
        );
        assert_eq!(object_key("not a url", "ans", "x"), None);
        // the bucket must be the path's first segment, not just somewhere in it
        assert_eq!(
            object_key("https://x.objectstore.eu/other/ans/k/", "ans", "x"),
            None
        );
    }

    #[test]
    fn the_upload_form_must_post_to_https() {
        let ans: Url = "https://ans.app/".parse().unwrap();
        assert!(check_action("https://x.objectstore.eu/ans/k/", &ans).is_ok());
        let e = check_action("http://x.objectstore.eu/ans/k/", &ans).unwrap_err();
        assert!(
            matches!(e, AnsError::Refused(ref m) if m.contains("https")),
            "{e}"
        );
        // a test server's own scheme is allowed for that server
        let test: Url = "http://127.0.0.1:4000/".parse().unwrap();
        assert!(check_action("http://127.0.0.1:4000/ans/k/", &test).is_ok());
    }

    #[test]
    fn uuids_are_version_4() {
        let u = uuid_v4();
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
        assert!(matches!(&u[19..20], "8" | "9" | "a" | "b"), "{u}");
        assert_ne!(u, uuid_v4());
    }
}
