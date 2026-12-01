use scraper::Html;

use super::{id_after, sel, text};
use crate::error::ParseError;
use crate::model::Course;

const PAGE: &str = "courses";

/// The course list (`/universities/178/courses`): `a[data-cy=course]` links to
/// `/routing/courses/{id}` inside `ul[data-js-courses]`.
pub fn courses(html: &str) -> Result<Vec<Course>, ParseError> {
    let doc = Html::parse_document(html);
    let list = doc
        .select(&sel("ul[data-js-courses]"))
        .next()
        .ok_or_else(|| ParseError::new(PAGE, "no course list (ul[data-js-courses])"))?;
    list.select(&sel("a[data-cy=course]"))
        .map(|a| {
            let href = a.value().attr("href").unwrap_or_default();
            let id = id_after(href, "courses")
                .ok_or_else(|| ParseError::new(PAGE, format!("course link without id: {href}")))?;
            Ok(Course { id, name: text(a) })
        })
        .collect()
}
