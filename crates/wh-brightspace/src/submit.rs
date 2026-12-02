//! Submitting a file to a dropbox folder, the way the Valence reference describes it:
//!
//! 1. Read the folder and the student's own submissions again (is it still open, may another
//!    submission be made, did anything change since the preview).
//! 2. Get the XSRF token Brightspace's own pages use (`GET /d2l/lp/auth/xsrf-tokens`,
//!    `referrerToken`): calls other than GET on the browser session need it as `X-Csrf-Token`.
//! 3. `POST /d2l/api/le/(v)/(orgUnitId)/dropbox/folders/(folderId)/submissions/mysubmissions/`
//!    as `multipart/mixed`: a JSON `RichText` part (the comment, empty), then the file part
//!    (`Content-Disposition: form-data; name=""; filename="…"`), streamed from the checked file.
//!    The token header is marked sensitive, and a redirect is not followed: a redirect to the
//!    login page means the session ended, any other one is unconfirmed (no other host ever gets
//!    the session's cookies).
//! 4. Read the submissions again: a new submission with the file must be there.
//!
//! All of it runs once ([`SessionManager::with_session_once`]) under the session lock (the POST
//! needs the session's cookies). Before the POST nothing was sent: a sign-out renews the session
//! and the write is not done ("run it again"). Brightspace refusing the POST with 400, 403, 404,
//! 405 or 413 created nothing (Valence reference) and is [`BsError::Refused`]; every other
//! failure from the POST on is [`BsError::Unconfirmed`] (check `bs_assignments` before trying
//! again). Never run against the real Brightspace while this was written: tested on a mock
//! server only (spec §10).
//!
//! [`SessionManager::with_session_once`]: wh_session::SessionManager::with_session_once

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::header::HeaderValue;
use tokio::io::AsyncReadExt;
use wh_http::files::{self, FileProblem, LocalFile, progress_reader, send_idle};
use wh_http::{Page, clock, safe_url};
use wh_session::{SecretStore, SessionError, Site};

use crate::client::{
    BsClient, LE, LP, Outcome, Step, bs_try, bs_url, enrolled, failed, folders, get_page, mine, one,
};
use crate::error::BsError;
use crate::model::{Phase, SubmissionOut, SubmissionRule, SubmitDone, SubmitPlan};
use crate::parse;
use crate::valence::{DropboxFolder, EntityDropbox, WhoAmI, XsrfTokens};

/// A due date closer than this (seconds) is pointed out in the preview.
const DUE_SOON_SECS: i64 = 5 * 60;

/// A large file over a slow connection.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(3600);

const AFTER_POST: &str = "the submission was sent, but it could not be confirmed; check \
`bs_assignments` before submitting again";

/// A local file problem as Brightspace's answer (nothing was sent).
fn refused(p: FileProblem) -> BsError {
    match p {
        FileProblem::Refused(m) => BsError::Refused(m),
        FileProblem::Io(m) => BsError::Io(m),
    }
}

/// The extension of `name`, lower case, without the dot.
fn extension(name: &str) -> Option<String> {
    let (_, ext) = name.rsplit_once('.')?;
    (!ext.is_empty()).then(|| ext.to_lowercase())
}

/// The folder's own file type list, when it has one this code can read.
fn custom_types(folder: &DropboxFolder) -> Option<Vec<String>> {
    let list = folder.custom_allowable_file_types.as_ref()?.as_array()?;
    let types: Vec<String> = list
        .iter()
        .filter_map(|v| v.as_str())
        .map(|t| t.trim().trim_start_matches('.').to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    (!types.is_empty()).then_some(types)
}

/// Whether the student may submit `name` to `folder` now (`now`: Unix seconds), given their
/// entry `mine`. `Ok(note)`: allowed, with a note for the summary when the folder limits file
/// types in a way this code cannot check.
pub fn submittable(
    folder: &DropboxFolder,
    mine: &[EntityDropbox],
    name: &str,
    now: i64,
) -> Result<Option<String>, BsError> {
    let title = &folder.name;
    if !matches!(folder.submission_type, 0 | 4) {
        return Err(BsError::Refused(format!(
            "{title:?} takes no file submissions in Brightspace (submission type {})",
            parse::submission_type(folder.submission_type)
        )));
    }
    if folder.dropbox_type == 1 {
        return Err(BsError::Refused(format!(
            "{title:?} is a group folder: group submissions are not supported yet; nothing was \
             submitted"
        )));
    }
    match parse::phase(folder, now) {
        Phase::Open => {}
        Phase::Upcoming => {
            let from = folder
                .availability
                .as_ref()
                .and_then(|a| a.start_date.as_deref());
            return Err(BsError::Refused(format!(
                "{title:?} opens for submissions on {}; nothing was submitted",
                from.and_then(clock::local_from_utc).unwrap_or_default()
            )));
        }
        Phase::Closed => {
            let until = folder
                .availability
                .as_ref()
                .and_then(|a| a.end_date.as_deref());
            return Err(BsError::Refused(format!(
                "{title:?} is closed since {} and takes no more submissions (special access a \
                 teacher gave is not visible to this tool); nothing was submitted",
                until.and_then(clock::local_from_utc).unwrap_or_default()
            )));
        }
    }
    let earlier = mine.iter().any(|e| !e.submissions.is_empty());
    if parse::rule(folder.submissions_rule) == Some(SubmissionRule::OnlyOne) && earlier {
        return Err(BsError::Refused(format!(
            "{title:?} allows one submission and there already is one; nothing was submitted"
        )));
    }
    if name.contains(['"', '\\', '\r', '\n']) {
        return Err(BsError::Refused(format!(
            "the file name {name:?} contains a quote, backslash or line break; rename the file first"
        )));
    }
    match folder.allowable_file_type {
        None | Some(0) => Ok(None),
        Some(kind) => match custom_types(folder) {
            Some(types) => match extension(name) {
                Some(ext) if types.contains(&ext) => Ok(None),
                _ => Err(BsError::Refused(format!(
                    "{title:?} accepts only these file types: {}; nothing was submitted",
                    types.join(", ")
                ))),
            },
            None => Ok(Some(format!(
                "Brightspace limits the file types of this folder (setting {kind}, which this \
                 tool cannot read); it may refuse the file."
            ))),
        },
    }
}

/// The submissions in `mine` as the tools show them.
fn submissions(
    course: u64,
    course_name: &str,
    folder: &DropboxFolder,
    mine: &[EntityDropbox],
    now: i64,
    site: &Site,
) -> Vec<SubmissionOut> {
    parse::assignment(
        course,
        course_name,
        folder.clone(),
        mine.to_vec(),
        now,
        &site.origin(),
    )
    .submissions
}

/// The `multipart/mixed` body around the file: the JSON part and the file part's head, and the
/// closing boundary.
fn envelope(boundary: &str, name: &str, mime: &str) -> (Vec<u8>, Vec<u8>) {
    let head = format!(
        "--{boundary}\r\nContent-Type: application/json\r\n\r\n{{\"Text\":\"\",\"Html\":null}}\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"\"; filename=\"{name}\"\r\n\
         Content-Type: {mime}\r\n\r\n"
    );
    let tail = format!("\r\n--{boundary}--\r\n");
    (head.into_bytes(), tail.into_bytes())
}

/// A boundary no file part will contain by chance.
fn boundary() -> String {
    let mut b = [0u8; 16];
    rand::fill(&mut b);
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("wh-{hex}")
}

/// One line of at most 200 characters from an error body.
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

/// From the POST on, nothing may be reported as "run it again": every failure is
/// [`BsError::Unconfirmed`], except Brightspace's explicit refusal.
fn after_post<T>(step: Step<T>) -> Step<T> {
    let cause = match step {
        Ok(Ok(v)) => return Ok(Ok(v)),
        Ok(Err(e @ (BsError::Unconfirmed(_) | BsError::Refused(_)))) => return Ok(Err(e)),
        Ok(Err(e)) => e.to_string(),
        Err(SessionError::SignedOut) => "Brightspace ended the session".to_owned(),
        Err(e) => e.to_string(),
    };
    Ok(Err(BsError::Unconfirmed(format!("{AFTER_POST}: {cause}"))))
}

/// Whether both lists name the same submissions (in any order).
fn same_ids(a: &[SubmissionOut], b: &[SubmissionOut]) -> bool {
    let ids = |s: &[SubmissionOut]| {
        let mut ids: Vec<u64> = s.iter().map(|s| s.id).collect();
        ids.sort_unstable();
        ids
    };
    ids(a) == ids(b)
}

/// A token that can be a header value (visible ASCII only).
fn usable_token(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(|b| (0x20..0x7f).contains(&b))
}

/// The folder `folder_id` of course `course`.
async fn folder(site: &Site, course: u64, folder_id: u64) -> Step<DropboxFolder> {
    let all = bs_try!(folders(site, course).await?);
    Ok(all
        .into_iter()
        .find(|f| f.id == folder_id)
        .ok_or_else(|| BsError::NotFound(format!("dropbox folder {folder_id} in course {course}"))))
}

impl<S: SecretStore + 'static> BsClient<S> {
    /// Preview of a submission: checks the file and the folder, sends nothing.
    pub async fn plan_submit(
        &self,
        course: &str,
        folder_id: u64,
        path: &Path,
    ) -> Outcome<SubmitPlan> {
        let file = match files::local_file(path) {
            Ok(file) => file,
            Err(e) => return Ok(failed(refused(e))),
        };
        let now = self.now();
        let file = &file;
        self.read(move |site| async move {
            let c = bs_try!(one(bs_try!(enrolled(&site).await?), course));
            let f = bs_try!(folder(&site, c.id, folder_id).await?);
            let entry = bs_try!(mine(&site, c.id, folder_id).await?);
            let note = bs_try!(submittable(&f, &entry, &file.name, now));
            let earlier = submissions(c.id, &c.name, &f, &entry, now, &site);
            let due = f.due_date.as_deref().and_then(clock::unix_from_utc);
            Ok(Ok(SubmitPlan {
                course_id: c.id,
                course: c.name,
                folder_id,
                folder: f.name.clone(),
                path: file.abs.to_string_lossy().into_owned(),
                file_name: file.name.clone(),
                size_bytes: file.size,
                modified: file.modified.clone(),
                file_id: file.file_id.clone(),
                due_at: f.due_date.as_deref().and_then(clock::local_from_utc),
                past_due: due.is_some_and(|d| now > d),
                due_soon: due.is_some_and(|d| now <= d && d - now < DUE_SOON_SECS),
                group: f.dropbox_type == 1,
                rule: parse::rule(f.submissions_rule),
                earlier,
                note,
            }))
        })
        .await
    }

    /// Submit the file of `plan` (see the module docs). The file must be unchanged since the
    /// preview, and the folder's submissions too.
    pub async fn submit(&self, plan: &SubmitPlan) -> Outcome<SubmitDone> {
        let idle = self.transfer_idle;
        let client = self;
        let planned = LocalFile {
            abs: PathBuf::from(&plan.path),
            name: plan.file_name.clone(),
            size: plan.size_bytes,
            modified: plan.modified.clone(),
            file_id: plan.file_id.clone(),
        };
        let (file, local) = match files::open_unchanged(&planned, "submitted").await {
            Ok(opened) => opened,
            Err(e) => return Ok(failed(refused(e))),
        };
        let file = std::sync::Mutex::new(Some(file));
        let (file, local) = (&file, &local);
        self.write(move |site| async move {
            // 1. nothing sent yet: a sign-out here renews the session without a submission.
            // The time is read under the lock: waiting for it may take long.
            let now = client.now();
            let (course, folder_id) = (plan.course_id, plan.folder_id);
            let f = bs_try!(folder(&site, course, folder_id).await?);
            let before = bs_try!(mine(&site, course, folder_id).await?);
            bs_try!(submittable(&f, &before, &local.name, now));
            let earlier = submissions(course, &plan.course, &f, &before, now, &site);
            if !same_ids(&earlier, &plan.earlier) {
                return Ok(Err(BsError::Refused(
                    "the submissions in this folder changed since the preview; nothing was \
                     submitted"
                        .into(),
                )));
            }
            // the deadline, the rule and the group flag are what the student confirmed
            let past_due = f
                .due_date
                .as_deref()
                .and_then(clock::unix_from_utc)
                .is_some_and(|d| now > d);
            if past_due != plan.past_due
                || parse::rule(f.submissions_rule) != plan.rule
                || (f.dropbox_type == 1) != plan.group
            {
                return Ok(Err(BsError::Refused(
                    "the folder's due date, submission rule or group setting changed since the \
                     preview; ask for a new preview; nothing was submitted"
                        .into(),
                )));
            }
            // 2. the XSRF token (never put in an error: the answer may hold anything)
            let page = bs_try!(get_page(&site, "/d2l/lp/auth/xsrf-tokens").await?);
            let token = match serde_json::from_str::<XsrfTokens>(&page.body) {
                Ok(t) if usable_token(&t.referrer_token) => t.referrer_token,
                _ => {
                    return Ok(Err(BsError::SiteChanged {
                        what: "xsrf token",
                        detail: "no usable referrerToken".into(),
                        url: safe_url(&page.url),
                    }));
                }
            };
            let target = bs_try!(bs_url(
                &site,
                &format!(
                    "/d2l/api/le/{LE}/{course}/dropbox/folders/{folder_id}/submissions/mysubmissions/"
                )
            ));
            let Some(file) = file.lock().ok().and_then(|mut f| f.take()) else {
                return Ok(Err(BsError::Refused(
                    "the file was already used for this submission; nothing was submitted".into(),
                )));
            };
            let mime = mime_guess::from_path(&local.name)
                .first_raw()
                .unwrap_or("application/octet-stream");
            let b = boundary();
            let (head, tail) = envelope(&b, &local.name, mime);
            let length = head.len() as u64 + local.size + tail.len() as u64;
            let reader = Cursor::new(head).chain(file.take(local.size)).chain(Cursor::new(tail));
            let (body, progress) = progress_reader(reader);
            // never in a log or a `Debug` print of the request
            let Ok(mut token) = HeaderValue::from_str(&token) else {
                return Ok(Err(BsError::SiteChanged {
                    what: "xsrf token",
                    detail: "no usable referrerToken".into(),
                    url: safe_url(&page.url),
                }));
            };
            token.set_sensitive(true);
            // a redirect is not followed: the answer to the POST is what counts, and another
            // host never gets the session's cookies
            let request = site
                .http
                .without_redirects()?
                .post(target)
                .header("Content-Type", format!("multipart/mixed; boundary={b}"))
                .header("Content-Length", length)
                .header("X-Csrf-Token", token)
                .body(body)
                .timeout(UPLOAD_TIMEOUT);
            // 3. from here on the outcome is "refused", "unconfirmed" or done
            let rest = async {
                let resp = match send_idle(request, idle, &progress).await {
                    Ok(resp) => resp,
                    Err(e) => return Ok(Err(BsError::Unconfirmed(format!("{AFTER_POST}: {e}")))),
                };
                let status = resp.status().as_u16();
                let url = resp.url().clone();
                if (300..=399).contains(&status) {
                    // a redirect to the login page: the session ended (→ unconfirmed)
                    let landing = resp
                        .headers()
                        .get("location")
                        .and_then(|l| l.to_str().ok())
                        .and_then(|l| url.join(l).ok());
                    if let Some(landing) = landing {
                        let landing = Page {
                            url: landing,
                            status: 200,
                            body: String::new(),
                        };
                        if site.signed_out(&landing) {
                            return Err(SessionError::SignedOut);
                        }
                    }
                    return Ok(Err(BsError::Unconfirmed(format!(
                        "{AFTER_POST}: Brightspace answered HTTP {status}"
                    ))));
                }
                let text = tokio::time::timeout(idle, resp.text())
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default();
                let answer = Page { url, status, body: text };
                if site.signed_out(&answer) {
                    return Err(SessionError::SignedOut);
                }
                match status {
                    200..=299 => {}
                    403 => {
                        // Brightspace's refusal, unless the session is gone
                        let me_url = bs_try!(bs_url(&site, &format!("/d2l/api/lp/{LP}/users/whoami")));
                        let me = site.http.get(&me_url).await?;
                        let works = me.status == 200
                            && site.on_origin(&me.url)
                            && parse::json::<WhoAmI>("whoami", &me.body).is_ok();
                        if !works {
                            return Ok(Err(BsError::Unconfirmed(format!(
                                "{AFTER_POST}: Brightspace answered HTTP 403 and the session no \
                                 longer works; log in again first"
                            ))));
                        }
                        let why = short_body(&answer.body);
                        return Ok(Err(BsError::Refused(format!(
                            "Brightspace refused the submission (HTTP 403{}{why}); nothing \
                             was submitted",
                            if why.is_empty() { "" } else { ": " }
                        ))));
                    }
                    400 | 404 | 405 | 413 => {
                        let why = short_body(&answer.body);
                        return Ok(Err(BsError::Refused(format!(
                            "Brightspace refused the submission (HTTP {status}{}{why}); nothing \
                             was submitted",
                            if why.is_empty() { "" } else { ": " }
                        ))));
                    }
                    status => {
                        return Ok(Err(BsError::Upstream {
                            status,
                            url: safe_url(&answer.url),
                        }));
                    }
                }
                // 4. the new submission must be listed
                let after = bs_try!(mine(&site, course, folder_id).await?);
                let all = submissions(course, &plan.course, &f, &after, now, &site);
                let new = all.iter().find(|s| {
                    !plan.earlier.iter().any(|e| e.id == s.id)
                        && s.files.iter().any(|f| f.name == local.name)
                });
                Ok(match new {
                    Some(s) => Ok(SubmitDone {
                        submission: s.clone(),
                        submissions: all.clone(),
                    }),
                    None => Err(BsError::Unconfirmed(format!(
                        "Brightspace accepted the request, but the folder does not list a new \
                         submission with {:?}; check `bs_assignments` before submitting again",
                        local.name
                    ))),
                })
            }
            .await;
            after_post(rest)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_envelope_is_multipart_mixed_like_the_reference() {
        let (head, tail) = envelope("B", "verslag.pdf", "application/pdf");
        assert_eq!(
            String::from_utf8(head).unwrap(),
            "--B\r\nContent-Type: application/json\r\n\r\n{\"Text\":\"\",\"Html\":null}\r\n\
             --B\r\nContent-Disposition: form-data; name=\"\"; filename=\"verslag.pdf\"\r\n\
             Content-Type: application/pdf\r\n\r\n"
        );
        assert_eq!(String::from_utf8(tail).unwrap(), "\r\n--B--\r\n");
        assert_ne!(boundary(), boundary());
    }

    #[test]
    fn submissions_are_compared_without_their_order() {
        let s = |id| SubmissionOut {
            id,
            submitted_at: None,
            late: false,
            comment: None,
            files: Vec::new(),
            files_removed: 0,
        };
        assert!(same_ids(&[s(2), s(1)], &[s(1), s(2)]));
        assert!(!same_ids(&[s(1)], &[s(1), s(2)]));
        assert!(usable_token("abc-DEF_1") && !usable_token("a\nb") && !usable_token(""));
    }

    #[test]
    fn errors_after_the_post_are_unconfirmed_unless_refused() {
        let e = after_post::<()>(Err(SessionError::SignedOut))
            .unwrap()
            .unwrap_err();
        assert!(
            matches!(&e, BsError::Unconfirmed(m) if m.contains("ended the session")),
            "{e}"
        );
        let e = after_post::<()>(Ok(Err(BsError::Upstream {
            status: 500,
            url: "u".into(),
        })))
        .unwrap()
        .unwrap_err();
        assert!(
            matches!(&e, BsError::Unconfirmed(m) if m.contains("HTTP 500")),
            "{e}"
        );
        let e = after_post::<()>(Ok(Err(BsError::Refused("no".into()))))
            .unwrap()
            .unwrap_err();
        assert!(matches!(e, BsError::Refused(_)));
    }
}
