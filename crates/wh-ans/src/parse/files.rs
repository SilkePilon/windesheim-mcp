use scraper::Html;

use super::{first, id_after, sel, text};
use crate::error::ParseError;
use crate::model::AnsFile;

const PAGE: &str = "files";

/// A result's files (`/…/results/{id}/files`): rows `li.box-row` with a link to
/// `/uploads/{id}/download` and the texts `Geüpload op …` and `door …`.
pub fn result_files(html: &str) -> Result<Vec<AnsFile>, ParseError> {
    let doc = Html::parse_document(html);
    let main = doc
        .select(&sel("main#main-content"))
        .next()
        .ok_or_else(|| ParseError::new(PAGE, "no main content"))?;
    if first(main, ".side-nav").is_none() {
        return Err(ParseError::new(PAGE, "no side navigation"));
    }
    main.select(&sel("li.box-row"))
        .map(|row| {
            let link = first(row, r#"a[href^="/uploads/"][href$="/download"]"#)
                .ok_or_else(|| ParseError::new(PAGE, "a file row without a download link"))?;
            let href = link.value().attr("href").unwrap_or_default();
            let upload_id = id_after(href, "uploads").ok_or_else(|| {
                ParseError::new(PAGE, format!("download link without id: {href}"))
            })?;
            let spans: Vec<String> = row.select(&sel("span")).map(text).collect();
            let after = |prefix: &str| {
                spans
                    .iter()
                    .find_map(|s| s.strip_prefix(prefix))
                    .map(|s| s.trim().to_owned())
            };
            Ok(AnsFile {
                upload_id,
                name: text(link),
                uploaded_at: after("Geüpload op"),
                uploaded_by: after("door"),
            })
        })
        .collect()
}
