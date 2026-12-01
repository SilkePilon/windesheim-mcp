use scraper::{ElementRef, Html};

use super::{first, id_after, non_empty, sel, text};
use crate::error::ParseError;
use crate::model::{Assignment, AssignmentsPage};
use crate::when;

const PAGE: &str = "assignments";

/// A course's assignment list (`/universities/178/courses/{id}/assignments`): one `li` per
/// assignment in `ul[data-js-assignments]` with an `a[data-cy=assignment]` link to `…/go_to`,
/// chips (`chip-success` = Ans' status, `chip-progress` = kind or location), and a date line.
/// A next page is a link inside `[data-js-pagy-load-more]`.
pub fn assignments(html: &str) -> Result<AssignmentsPage, ParseError> {
    let doc = Html::parse_document(html);
    let list = doc
        .select(&sel("ul[data-js-assignments]"))
        .next()
        .ok_or_else(|| ParseError::new(PAGE, "no assignment list (ul[data-js-assignments])"))?;
    let course = doc
        .select(&sel(".breadcrumb-item--current"))
        .next()
        .map(text)
        .ok_or_else(|| ParseError::new(PAGE, "no course name (.breadcrumb-item--current)"))?;
    let assignments = list
        .select(&sel("a[data-cy=assignment]"))
        .map(|a| assignment(a, &course))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(AssignmentsPage {
        assignments,
        next_page: next_page(&doc)?,
    })
}

fn assignment(link: ElementRef<'_>, course: &str) -> Result<Assignment, ParseError> {
    let href = link.value().attr("href").unwrap_or_default();
    let (Some(id), Some(course_id)) = (id_after(href, "assignments"), id_after(href, "courses"))
    else {
        return Err(ParseError::new(
            PAGE,
            format!("assignment link without ids: {href}"),
        ));
    };
    // the `li` that holds the link, its chips and its date line
    let item = link
        .ancestors()
        .filter_map(ElementRef::wrap)
        .find(|e| e.value().name() == "li")
        .ok_or_else(|| ParseError::new(PAGE, "assignment link outside a list item"))?;
    let ans_status = first(item, ".chip-success").map(text).and_then(non_empty);
    let mut kind = None;
    for chip in item.select(&sel(".chip-progress")) {
        // the location chip carries a `room` icon and a room count; the kind chip a `dashboard` icon
        let icon = first(chip, ".chip__icon").map(text).unwrap_or_default();
        if icon == "dashboard" {
            kind = first(chip, "span.truncate").map(text).and_then(non_empty);
        }
    }
    let date_line = first(item, "ul li");
    let spans: Vec<String> = date_line
        .map(|li| li.select(&sel("span")).map(text).collect())
        .unwrap_or_default();
    let dates = spans.first().cloned().and_then(non_empty);
    // `<span>date</span> <span>·</span> <span>location</span>`
    let location = match spans.as_slice() {
        [_, dot, loc, ..] if dot == "·" => non_empty(loc.clone()),
        _ => None,
    };
    let (starts_at, ends_at) = match dates.as_deref().and_then(when::span) {
        Some((s, e)) => (Some(s), Some(e)),
        None => (None, None),
    };
    Ok(Assignment {
        id,
        course_id,
        course: course.to_owned(),
        title: text(link),
        kind,
        ans_status,
        dates,
        starts_at,
        ends_at,
        location,
    })
}

/// `[data-js-pagy-load-more]` is empty on the last page. A link in it is the next page; anything
/// else in it is a pagination we do not know.
fn next_page(doc: &Html) -> Result<Option<String>, ParseError> {
    let Some(more) = doc.select(&sel("[data-js-pagy-load-more]")).next() else {
        return Err(ParseError::new(
            PAGE,
            "no pagination marker ([data-js-pagy-load-more])",
        ));
    };
    if let Some(href) = more
        .select(&sel("a[href]"))
        .next()
        .and_then(|a| a.value().attr("href"))
    {
        return Ok(Some(href.to_owned()));
    }
    if more.children().any(|c| {
        c.value().is_element() || c.value().as_text().is_some_and(|t| !t.trim().is_empty())
    }) {
        return Err(ParseError::new(
            PAGE,
            "unknown pagination (content without a link)",
        ));
    }
    Ok(None)
}
