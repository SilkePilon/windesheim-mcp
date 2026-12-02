use scraper::{ElementRef, Html};

use super::{first, id_after, non_empty, sel, text};
use crate::error::ParseError;
use crate::model::{Dropzone, ReadyForm, Secret, Upload, UploadState, UploadsPage};

const PAGE: &str = "uploads";

/// An assignment's uploads page (`/…/assignments/{id}/uploads`): `[data-js-uploads-index]` with the
/// uploaded files (`li[data-js-upload][data-upload-id]`), the Dropzone form to the object store
/// (`form[data-js-dropzone]`), and either the submit form (`form[action$="/ready"]`) or a disabled
/// `Ingeleverd` button. A `Resultaat` tab (`a[data-cy=result-tab]`) links the result.
pub fn uploads(html: &str) -> Result<UploadsPage, ParseError> {
    let doc = Html::parse_document(html);
    let index = doc
        .select(&sel("[data-js-uploads-index]"))
        .next()
        .ok_or_else(|| ParseError::new(PAGE, "no uploads index ([data-js-uploads-index])"))?;
    let title = doc
        .select(&sel("title"))
        .next()
        .map(text)
        .and_then(|t| t.split_once('·').map(|(_, rest)| rest.trim().to_owned()))
        .and_then(non_empty)
        .ok_or_else(|| ParseError::new(PAGE, "no title"))?;
    let assignment_id = doc
        .select(&sel(r#"a.mdc-tab[href$="/uploads"]"#))
        .find_map(|a| id_after(a.value().attr("href")?, "assignments"))
        .ok_or_else(|| ParseError::new(PAGE, "no uploads tab with the assignment id"))?;
    // the breadcrumb's course link (`/routing/courses/{id}`)
    let course = doc
        .select(&sel(
            r#"nav.breadcrumb a.breadcrumb-item[href^="/routing/courses/"]"#,
        ))
        .next()
        .map(text)
        .and_then(non_empty);
    let result_id = doc
        .select(&sel(r#"a[data-cy="result-tab"]"#))
        .find_map(|a| id_after(a.value().attr("href")?, "results"));
    let uploads = index
        .select(&sel("[data-js-uploads] li[data-js-upload][data-upload-id]"))
        .map(|li| {
            let id = li.value().attr("data-upload-id").unwrap_or_default();
            Ok(Upload {
                upload_id: id
                    .parse()
                    .map_err(|_| ParseError::new(PAGE, format!("upload id {id:?}")))?,
                name: li
                    .value()
                    .attr("data-upload-file-name")
                    .map(str::to_owned)
                    .ok_or_else(|| ParseError::new(PAGE, format!("upload {id}: no file name")))?,
                uploaded_at: first(li, "span.text-support").map(text).and_then(non_empty),
            })
        })
        .collect::<Result<Vec<_>, ParseError>>()?;
    let ready = match first(index, r#"form[action$="/ready"]"#) {
        Some(form) => Some(ReadyForm {
            action: form.value().attr("action").unwrap_or_default().to_owned(),
            token: first(form, r#"input[name="authenticity_token"]"#)
                .and_then(|i| i.value().attr("value"))
                .map(|v| Secret(v.to_owned()))
                .ok_or_else(|| {
                    ParseError::new(PAGE, "the submit form has no authenticity_token")
                })?,
            enabled: first(form, "button[data-js-submit]")
                .is_some_and(|b| b.value().attr("disabled").is_none()),
        }),
        None => None,
    };
    let submitted = index
        .select(&sel("button"))
        .any(|b| matches!(text(b).as_str(), "Ingeleverd" | "Submitted"));
    let state = match (&ready, submitted) {
        (Some(_), false) => UploadState::Open,
        (None, true) => UploadState::Submitted,
        (Some(_), true) => {
            return Err(ParseError::new(PAGE, "both a submit form and 'Ingeleverd'"));
        }
        (None, false) => {
            return Err(ParseError::new(
                PAGE,
                "neither the submit form nor the 'Ingeleverd' button",
            ));
        }
    };
    let dropzone = first(index, "form[data-js-dropzone]")
        .map(dropzone)
        .transpose()?;
    let csrf_token = doc
        .select(&sel(r#"meta[name="csrf-token"]"#))
        .next()
        .and_then(|m| m.value().attr("content"))
        .map(|v| Secret(v.to_owned()));
    if dropzone.is_some() && csrf_token.is_none() {
        // Ans' script sends it with the upload notice
        return Err(ParseError::new(
            PAGE,
            "an upload form without <meta name=csrf-token>",
        ));
    }
    Ok(UploadsPage {
        assignment_id,
        title,
        course,
        result_id,
        uploads,
        state,
        ready,
        dropzone,
        csrf_token,
    })
}

fn dropzone(form: ElementRef<'_>) -> Result<Dropzone, ParseError> {
    let attr = |name: &str| form.value().attr(name);
    let action = attr("action")
        .filter(|a| a.starts_with("https://") || a.starts_with("http://"))
        .ok_or_else(|| ParseError::new(PAGE, "the upload form has no absolute action"))?
        .to_owned();
    let fields: Vec<(String, Secret)> = form
        .select(&sel("input[name]"))
        .map(|i| {
            (
                i.value().attr("name").unwrap_or_default().to_owned(),
                Secret(i.value().attr("value").unwrap_or_default().to_owned()),
            )
        })
        .collect();
    for required in ["bucket", "signature", "expires"] {
        if !fields.iter().any(|(k, _)| k == required) {
            return Err(ParseError::new(
                PAGE,
                format!("the upload form has no {required} field"),
            ));
        }
    }
    let params_json = attr("data-params")
        .ok_or_else(|| ParseError::new(PAGE, "the upload form has no data-params"))?;
    let params = match serde_json::from_str::<serde_json::Value>(params_json) {
        Ok(serde_json::Value::Object(map)) => map
            .into_iter()
            .map(|(k, v)| {
                let v = match v {
                    serde_json::Value::String(s) => s,
                    other => other.to_string(),
                };
                (k, v)
            })
            .collect(),
        _ => {
            return Err(ParseError::new(
                PAGE,
                "the upload form's data-params is not an object",
            ));
        }
    };
    let blocked_extensions = match attr("data-js-extension-blacklist") {
        None => Vec::new(),
        Some(json) => serde_json::from_str::<Vec<String>>(json)
            .map_err(|_| ParseError::new(PAGE, "unreadable extension list"))?
            .into_iter()
            .map(|e| e.to_lowercase())
            .collect(),
    };
    Ok(Dropzone {
        action,
        fields,
        params,
        with_timestamp: attr("data-js-with-timestamp") == Some("true"),
        size_limit_mb: attr("data-js-size-limit").and_then(|v| v.parse().ok()),
        blocked_extensions,
        upload_url: attr("data-url").map(str::to_owned),
        multiple: match attr("data-js-multiple") {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        },
    })
}
