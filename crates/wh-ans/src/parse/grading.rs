use scraper::{ElementRef, Html};

use super::{first, has_class, sel, text};
use crate::error::ParseError;
use crate::model::{Grading, Level, Objective, Score};

const PAGE: &str = "grading";

/// A question's grading view (`/…/grading/view/{submission}?nav=result`): the review panel with the
/// question, its learning objectives, the score summary, the rubric levels
/// (`[id^=criteria_submission_] > .score`, the chosen one has `score--selected`, teacher comments in
/// `[data-cy=criteria-comment]`), the "none of the above" level, and `[data-js-review-ids]`.
pub fn grading(html: &str) -> Result<Grading, ParseError> {
    let doc = Html::parse_document(html);
    let panel = doc
        .select(&sel("[data-js-review-panel]"))
        .next()
        .ok_or_else(|| ParseError::new(PAGE, "no review panel ([data-js-review-panel])"))?;
    let ids = doc
        .select(&sel("[data-js-review-ids]"))
        .next()
        .ok_or_else(|| ParseError::new(PAGE, "no ids ([data-js-review-ids])"))?;
    let id = |name: &str| {
        ids.value()
            .attr(name)
            .and_then(|v| v.parse::<u64>().ok())
            .ok_or_else(|| ParseError::new(PAGE, format!("no {name}")))
    };
    let question = first(panel, r#"[id^="header_subquestion_"]"#)
        .or_else(|| first(panel, r#"[id^="header_question_"]"#))
        .map(text)
        .ok_or_else(|| ParseError::new(PAGE, "no question header"))?;
    let objectives = panel
        .select(&sel(r#"[id^="objectives_subquestion_"] li"#))
        .map(|li| Objective {
            name: first(li, ".text-body").map(text).unwrap_or_default(),
            code: first(li, ".text-support").map(text).unwrap_or_default(),
        })
        .collect();
    let score = first(panel, r#"[data-cy="submission-score"]"#).map(|el| {
        let max = el
            .parent()
            .and_then(ElementRef::wrap)
            .and_then(|p| p.select(&sel(".text-support")).last())
            .map(text)
            .unwrap_or_default();
        Score {
            achieved: el
                .value()
                .attr("data-value")
                .map_or_else(|| text(el), str::to_owned),
            max: max.split_whitespace().next().unwrap_or_default().to_owned(),
            percent: None,
        }
    });
    let mut levels = Vec::new();
    if let Some(criteria) = first(panel, r#"[id^="criteria_submission_"]"#) {
        for el in criteria.select(&sel(".score")) {
            let nested = el
                .ancestors()
                .filter_map(ElementRef::wrap)
                .take_while(|a| *a != criteria)
                .any(|a| has_class(a, "score"));
            if !nested && el.value().attr("data-cy") != Some("none-above-score") {
                levels.push(level(el)?);
            }
        }
    }
    if let Some(none) = first(panel, r#"[data-cy="none-above-score"]"#) {
        let title = first(none, ".text-title")
            .ok_or_else(|| ParseError::new(PAGE, "'none of the above' without a title"))?;
        let parts: Vec<String> = title
            .children()
            .filter_map(ElementRef::wrap)
            .map(text)
            .collect();
        let (Some(name), Some(points)) = (
            parts.first().filter(|p| !p.is_empty()),
            parts.get(1).filter(|p| !p.is_empty()),
        ) else {
            return Err(ParseError::new(
                PAGE,
                "'none of the above' without name or points",
            ));
        };
        levels.push(Level {
            name: name.clone(),
            points: points.clone(),
            description: String::new(),
            selected: has_class(none, "score--selected"),
            comments: comments(none),
        });
    }
    if score.is_some() {
        if levels.is_empty() {
            return Err(ParseError::new(PAGE, "a score but no rubric levels"));
        }
        if !levels.iter().any(|l| l.selected) {
            return Err(ParseError::new(PAGE, "a score but no selected level"));
        }
    }
    if levels.iter().filter(|l| l.selected).count() > 1 {
        return Err(ParseError::new(PAGE, "more than one selected level"));
    }
    // comments that belong to no level
    let comments = panel
        .select(&sel(r#"[data-cy*="comment"]"#))
        .filter(|c| {
            !c.ancestors()
                .filter_map(ElementRef::wrap)
                .any(|a| has_class(a, "score"))
        })
        .map(text)
        .filter(|t| !t.is_empty())
        .collect();
    Ok(Grading {
        submission_id: id("data-submission-id")?,
        result_id: id("data-result-id")?,
        question,
        objectives,
        score,
        levels,
        comments,
    })
}

fn level(el: ElementRef<'_>) -> Result<Level, ParseError> {
    let name = first(el, ".text-title.f4.d-flex.flex-grow")
        .map(text)
        .filter(|n| !n.is_empty())
        .ok_or_else(|| ParseError::new(PAGE, "a rubric level without a name"))?;
    Ok(Level {
        points: first(el, ".flex-shrink-0 .text-title")
            .map(text)
            .unwrap_or_default(),
        description: first(el, ".text-body article")
            .map(text)
            .unwrap_or_default(),
        selected: has_class(el, "score--selected"),
        comments: comments(el),
        name,
    })
}

fn comments(el: ElementRef<'_>) -> Vec<String> {
    el.select(&sel(r#"[data-cy="criteria-comment"]"#))
        .map(text)
        .filter(|t| !t.is_empty())
        .collect()
}
