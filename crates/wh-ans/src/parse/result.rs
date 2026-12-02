use scraper::{ElementRef, Html};

use super::{first, has_class, id_after, non_empty, score, sel, text};
use crate::error::ParseError;
use crate::model::{Fact, Question, ResultPage};

const PAGE: &str = "result";

/// A result page (`/results/{id}`): a summary box (label/value rows), a side navigation
/// (`Opgaven`, `Leerdoelen`, `Bestanden`), and per subset (`[data-js-subsets] > div`) the
/// questions with a link to their grading view and their points; or only a notice such as
/// `Geen toetsinzage`.
pub fn result(html: &str) -> Result<ResultPage, ParseError> {
    let doc = Html::parse_document(html);
    let main = doc
        .select(&sel("main#main-content"))
        .next()
        .ok_or_else(|| ParseError::new(PAGE, "no main content"))?;
    let result_id = main
        .select(&sel(r#".side-nav a[href^="/results/"]"#))
        .find_map(|a| id_after(a.value().attr("href")?, "results"))
        .ok_or_else(|| ParseError::new(PAGE, "no result link in the side navigation"))?;
    let title = doc
        .select(&sel(".breadcrumb-item--current"))
        .next()
        .map(text)
        .and_then(non_empty)
        .ok_or_else(|| ParseError::new(PAGE, "no title (.breadcrumb-item--current)"))?;
    let summary = first(main, ".box").ok_or_else(|| ParseError::new(PAGE, "no summary box"))?;
    let facts: Vec<Fact> = summary
        .select(&sel("div.d-flex.flex-justify-between"))
        .filter_map(|row| {
            let spans: Vec<ElementRef<'_>> = row.children().filter_map(ElementRef::wrap).collect();
            let [label, value] = spans.as_slice() else {
                return None;
            };
            let label = text(*label);
            (!label.is_empty()).then(|| Fact {
                label,
                value: text(*value),
            })
        })
        .collect();
    let fact = |label: &str| {
        facts
            .iter()
            .find(|f| f.label == label)
            .map(|f| f.value.clone())
    };
    // only the side navigation and the breadcrumb belong to this result
    let assignment_id = main
        .select(&sel(r#".side-nav a[href*="/assignments/"]"#))
        .chain(doc.select(&sel(r#".breadcrumb a[href*="/assignments/"]"#)))
        .find_map(|a| id_after(a.value().attr("href")?, "assignments"));
    let files_path = main
        .select(&sel(r#".side-nav a[href$="/files"]"#))
        .next()
        .and_then(|a| a.value().attr("href"))
        .map(str::to_owned);
    let mut questions = Vec::new();
    if let Some(subsets) = first(main, "[data-js-subsets]") {
        for subset in subsets.children().filter_map(ElementRef::wrap) {
            let section = first(subset, "h4").map(text).unwrap_or_default();
            for link in subset.select(&sel(r#"a.text-link[href*="/grading/view/"]"#)) {
                questions.push(question(link, &section)?);
            }
        }
    }
    let total = main
        .select(&sel("div.d-flex.flex-items-center.flex-justify-between"))
        .find_map(|row| {
            let spans: Vec<ElementRef<'_>> = row.children().filter_map(ElementRef::wrap).collect();
            match spans.as_slice() {
                [label, value] if text(*label) == "Som van behaalde punten" => score(&text(*value)),
                _ => None,
            }
        });
    let notices: Vec<String> = main
        .select(&sel(".blankslate"))
        .map(text)
        .filter(|t| !t.is_empty())
        .collect();
    let points_text = fact("Punten");
    let points = points_text.as_deref().and_then(score);
    if let Some(raw) = &points_text {
        if points.is_none() && !matches!(raw.as_str(), "" | "-" | "\u{2013}") {
            return Err(ParseError::new(PAGE, format!("unreadable points: {raw:?}")));
        }
        if points.is_some() && questions.is_empty() {
            return Err(ParseError::new(PAGE, "points but no questions found"));
        }
    }
    if questions.is_empty() && notices.is_empty() && points.is_none() {
        return Err(ParseError::new(PAGE, "no questions, notice or points"));
    }
    Ok(ResultPage {
        result_id,
        assignment_id,
        title,
        submitted_at: fact("Ingeleverd op"),
        points,
        facts,
        questions,
        total,
        notices,
        files_path,
    })
}

/// The first line of a question's text, the one Ans shows (`.line-clamp-1`): the text up to
/// the next block (`<div>`, `<p>`, `<br>`, ...) once there is any. A teacher may put more
/// below the title ("Omschrijving").
fn first_line(el: ElementRef<'_>) -> String {
    const BLOCKS: [&str; 12] = [
        "div", "p", "br", "li", "ul", "ol", "h1", "h2", "h3", "h4", "h5", "h6",
    ];
    let mut out = String::new();
    for node in el.descendants().skip(1) {
        if let Some(t) = node.value().as_text() {
            out.push_str(t);
            out.push(' ');
        } else if let Some(e) = node.value().as_element()
            && BLOCKS.contains(&e.name())
            && !out.trim().is_empty()
        {
            break;
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn question(link: ElementRef<'_>, section: &str) -> Result<Question, ParseError> {
    let href = link.value().attr("href").unwrap_or_default().to_owned();
    let code = text(link);
    let row = link
        .ancestors()
        .filter_map(ElementRef::wrap)
        .find(|e| has_class(*e, "flex-justify-between"))
        .ok_or_else(|| ParseError::new(PAGE, format!("question {code}: no row")))?;
    Ok(Question {
        title: first(row, ".line-clamp-1")
            .map(first_line)
            .ok_or_else(|| ParseError::new(PAGE, format!("question {code}: no title")))?,
        section: section.to_owned(),
        score: first(row, ".flex-shrink-0")
            .map(text)
            .as_deref()
            .and_then(score),
        grading_path: href,
        code,
    })
}
