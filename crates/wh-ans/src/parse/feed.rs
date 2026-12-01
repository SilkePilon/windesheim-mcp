use scraper::Html;

use super::{first, id_after, sel, text};
use crate::error::ParseError;
use crate::model::{FeedEntry, ResultsFeed};
use crate::when;

const PAGE: &str = "results feed";

/// The results feed (`/my/results` or `/my/results.turbo_stream?month=…`, a turbo stream): per
/// date heading (`.text-body.capitalize`) links `a[href^="/results/"]` with two tooltip spans
/// (course, assignment); the `pagination` frame links the previous period.
pub fn results_feed(html: &str) -> Result<ResultsFeed, ParseError> {
    if !html.contains("<turbo-stream") {
        return Err(ParseError::new(PAGE, "not a turbo stream"));
    }
    // the HTML parser reads the content of every <template> (with or without attributes)
    let doc = Html::parse_fragment(html);
    let links = doc.select(&sel(r#"a[href^="/results/"]"#)).count();
    let mut entries = Vec::new();
    for group in doc.select(&sel("div.d-flex.flex-column.gap-1")) {
        let Some(heading) = first(group, ".text-body.capitalize") else {
            if group
                .select(&sel(r#"a[href^="/results/"]"#))
                .next()
                .is_some()
            {
                return Err(ParseError::new(
                    PAGE,
                    "result links in a group without a date heading",
                ));
            }
            continue;
        };
        let date = text(heading);
        for a in group.select(&sel(r#"a[href^="/results/"]"#)) {
            let href = a.value().attr("href").unwrap_or_default();
            let result_id = id_after(href, "results")
                .ok_or_else(|| ParseError::new(PAGE, format!("result link without id: {href}")))?;
            let labels: Vec<String> = a
                .select(&sel("span[data-controller=tooltip]"))
                .map(text)
                .collect();
            let [course, assignment] = labels.as_slice() else {
                return Err(ParseError::new(
                    PAGE,
                    format!(
                        "result {result_id}: expected course and assignment, found {} labels",
                        labels.len()
                    ),
                ));
            };
            entries.push(FeedEntry {
                result_id,
                date: date.clone(),
                day: when::day(&date),
                course: course.clone(),
                assignment: assignment.clone(),
            });
        }
    }
    if entries.len() != links {
        return Err(ParseError::new(
            PAGE,
            format!("{links} result links but {} entries parsed", entries.len()),
        ));
    }
    let older = doc
        .select(&sel("turbo-frame#pagination a[href]"))
        .next()
        .and_then(|a| a.value().attr("href"))
        .map(str::to_owned);
    Ok(ResultsFeed { entries, older })
}
