use scraper::Html;

use super::{first, id_after, sel, text};
use crate::error::ParseError;
use crate::model::{Schedule, ScheduleItem};
use crate::when;

const PAGE: &str = "schedule";

/// The planning (`/my/schedule?date=…`): one week in `turbo-frame#calendar`; each event's menu has
/// an `a.dropdown-item` to `/routing/assignments/{id}` with the course and title and a timer
/// element whose start/end attributes carry the exact times.
pub fn schedule(html: &str) -> Result<Schedule, ParseError> {
    let doc = Html::parse_document(html);
    let calendar = doc
        .select(&sel("turbo-frame#calendar"))
        .next()
        .ok_or_else(|| ParseError::new(PAGE, "no calendar (turbo-frame#calendar)"))?;
    let week = first(calendar, ".f4")
        .map(text)
        .filter(|w| w.starts_with("Week") || w.starts_with("week"))
        .ok_or_else(|| ParseError::new(PAGE, "no week heading"))?;
    let nav = |label: &str| {
        calendar
            .select(&sel(&format!(r#"a[aria-label="{label}"]"#)))
            .next()
            .and_then(|a| a.value().attr("href"))
            .map(str::to_owned)
    };
    let mut items: Vec<ScheduleItem> = Vec::new();
    for a in calendar.select(&sel(r#"a.dropdown-item[href^="/routing/assignments/"]"#)) {
        let href = a.value().attr("href").unwrap_or_default();
        let assignment_id = id_after(href, "assignments")
            .ok_or_else(|| ParseError::new(PAGE, format!("planning link without id: {href}")))?;
        if items.iter().any(|i| i.assignment_id == assignment_id) {
            continue;
        }
        let timer = first(a, "[data-assignment--timer-start-at-value]").ok_or_else(|| {
            ParseError::new(PAGE, format!("assignment {assignment_id}: no timer"))
        })?;
        let at = |name: &str| {
            timer
                .value()
                .attr(name)
                .and_then(when::timer)
                .ok_or_else(|| {
                    ParseError::new(
                        PAGE,
                        format!("assignment {assignment_id}: unreadable {name}"),
                    )
                })
        };
        let names: Vec<String> = a.select(&sel(".f6 > div")).map(text).collect();
        let [course, title] = names.as_slice() else {
            return Err(ParseError::new(
                PAGE,
                format!(
                    "assignment {assignment_id}: expected course and title, found {} parts",
                    names.len()
                ),
            ));
        };
        items.push(ScheduleItem {
            assignment_id,
            course: course.clone(),
            title: title.clone(),
            starts_at: at("data-assignment--timer-start-at-value")?,
            ends_at: at("data-assignment--timer-end-at-value")?,
            when: first(a, ".calendar-event__time")
                .map(text)
                .unwrap_or_default(),
        });
    }
    Ok(Schedule {
        week,
        items,
        previous: nav("Vorige week"),
        next: nav("Volgende week"),
    })
}
