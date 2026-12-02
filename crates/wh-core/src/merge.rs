//! Merging items of several sources: sorting, and one item for what two sources both list.

use crate::item::{Item, Kind};

/// Lower case letters and digits, every other run of characters one space, with a space at both
/// ends (so `contains` compares whole words).
pub fn words(s: &str) -> String {
    let mut out = String::from(" ");
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    if !out.ends_with(' ') {
        out.push(' ');
    }
    out
}

/// Words that say nothing about which course is meant.
const COMMON: [&str; 8] = ["van", "het", "der", "den", "and", "the", "voor", "met"];

/// The words of a course name that can tell courses apart: at least 3 characters, not only
/// digits (years like `26/27`), not a common word.
fn course_words(course: &str) -> Vec<String> {
    words(course)
        .split_whitespace()
        .filter(|w| w.chars().count() >= 3)
        .filter(|w| !w.chars().all(|c| c.is_ascii_digit()))
        .filter(|w| !COMMON.contains(w))
        .map(str::to_owned)
        .collect()
}

/// Two items may be about one course: either has no course, or their course names (which Ans and
/// Brightspace write differently) share a telling word.
pub fn courses_fit(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            let wb = course_words(b);
            course_words(a).iter().any(|w| wb.contains(w))
        }
        _ => true,
    }
}

/// Two items name the same thing: the same moment (to the minute), courses that fit, and one
/// title, as whole words, within the other (at least 4 characters). Items of one source are
/// never merged.
pub fn same(a: &Item, b: &Item) -> bool {
    if a.source == b.source || !courses_fit(a.course.as_deref(), b.course.as_deref()) {
        return false;
    }
    let (Some(ta), Some(tb)) = (a.at_unix, b.at_unix) else {
        return false;
    };
    if ta / 60 != tb / 60 {
        return false;
    }
    let (wa, wb) = (words(&a.title), words(&b.title));
    let (short, long) = if wa.len() <= wb.len() {
        (wa, wb)
    } else {
        (wb, wa)
    };
    short.trim().len() >= 4 && long.contains(&short)
}

/// Which of two equal items stays: an assignment or folder before a calendar event, else the
/// earlier source (Ans, Brightspace, mijn).
fn rank(item: &Item) -> (u8, crate::item::Origin) {
    let kind = match item.kind {
        Kind::Assignment | Kind::Dropbox => 0,
        _ => 1,
    };
    (kind, item.source)
}

/// Sorted by moment (items without one last), then source and title; an item that another
/// source also lists is merged into one, with the other's reference in `also`. A kept item takes
/// at most one item of each other source.
pub fn merged(mut items: Vec<Item>) -> Vec<Item> {
    items.sort_by_key(rank);
    let mut out: Vec<(Item, Vec<crate::item::Origin>)> = Vec::new();
    for item in items {
        match out
            .iter_mut()
            .find(|(kept, taken)| !taken.contains(&item.source) && same(kept, &item))
        {
            Some((kept, taken)) => {
                taken.push(item.source);
                kept.also.push(item.reference);
                kept.also.extend(item.also);
            }
            None => out.push((item, Vec::new())),
        }
    }
    let mut out: Vec<Item> = out.into_iter().map(|(i, _)| i).collect();
    out.sort_by(|a, b| {
        (a.at_unix.is_none(), a.at_unix, a.source, &a.title).cmp(&(
            b.at_unix.is_none(),
            b.at_unix,
            b.source,
            &b.title,
        ))
    });
    out
}

/// The id of the assignment a results-feed entry is about: the one assignment of the list with
/// the same title (as words) in the same course (one course name, as words, within the other).
pub fn feed_assignment(f: &wh_ans::FeedEntry, list: &[wh_ans::Assignment]) -> Option<u64> {
    let (title, course) = (words(&f.assignment), words(&f.course));
    let mut found = list.iter().filter(|a| {
        let c = words(&a.course);
        words(&a.title) == title && (c.contains(&course) || course.contains(&c))
    });
    match (found.next(), found.next()) {
        (Some(a), None) => Some(a.id),
        _ => None,
    }
}

/// The numbers a dropbox link names as a folder: the value of `db=`, the path segment after
/// `folders`, and every path segment that is a number (exact numbers, so `db=12` is not `123`).
fn folder_ids(link: &str) -> Vec<u64> {
    let (path, query) = link.split_once('?').unwrap_or((link, ""));
    let mut ids: Vec<u64> = query
        .split(['&', '#'])
        .filter_map(|p| p.strip_prefix("db="))
        .filter_map(|v| v.parse().ok())
        .collect();
    ids.extend(
        path.split(['/', '#'])
            .filter_map(|segment| segment.parse::<u64>().ok()),
    );
    ids
}

/// Brightspace calendar events that belong to a listed dropbox folder (the folder's own due-date
/// event links to the folder, in the same course): left out, the folder stays.
pub fn without_folder_events(
    events: Vec<wh_brightspace::Event>,
    folders: &[wh_brightspace::Assignment],
) -> Vec<wh_brightspace::Event> {
    events
        .into_iter()
        .filter(|e| {
            let Some(link) = e.link.as_deref() else {
                return true;
            };
            let link = link.to_lowercase();
            if !link.contains("dropbox") {
                return true;
            }
            let ids = folder_ids(&link);
            !folders
                .iter()
                .any(|f| Some(f.course_id) == e.course_id && ids.contains(&f.id))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::Origin;

    fn item(source: Origin, kind: Kind, title: &str, at: Option<i64>) -> Item {
        Item {
            source,
            kind,
            course: None,
            title: title.into(),
            at: None,
            at_unix: at,
            starts_at: None,
            detail: None,
            reference: format!("{}:{title}", source.as_str()),
            url: None,
            also: Vec::new(),
        }
    }

    #[test]
    fn words_are_compared_whole() {
        assert_eq!(words("DP18 - IP-plan!"), " dp18 ip plan ");
        assert!(words("Inleverpunt DP18 - IP plan").contains(&words("DP18 IP Plan")));
        assert!(!words("DP180").contains(&words("DP18")));
    }

    #[test]
    fn the_same_deadline_in_two_sources_becomes_one_item() {
        let t = Some(1_797_000_000);
        let ans = item(Origin::Ans, Kind::Assignment, "DP18 - IP Plan", t);
        let event = item(
            Origin::Brightspace,
            Kind::Event,
            "Inleverpunt DP18 IP plan",
            t,
        );
        let other = item(Origin::Brightspace, Kind::Event, "DP19 Simulatie", t);
        let later = item(
            Origin::Brightspace,
            Kind::Event,
            "DP18 IP Plan",
            Some(1_797_000_060),
        );
        let none = item(Origin::Mijn, Kind::News, "DP18 IP Plan", None);
        let out = merged(vec![none, later, event, other, ans]);
        let titles: Vec<&str> = out.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "DP18 - IP Plan",
                "DP19 Simulatie",
                "DP18 IP Plan",
                "DP18 IP Plan"
            ]
        );
        assert_eq!(out[0].also, vec!["brightspace:Inleverpunt DP18 IP plan"]);
        assert!(out[3].at_unix.is_none());
    }

    fn in_course(mut i: Item, course: &str) -> Item {
        i.course = Some(course.into());
        i
    }

    #[test]
    fn the_same_title_in_two_unrelated_courses_is_not_merged() {
        let t = Some(1_797_000_000);
        let ans = in_course(
            item(Origin::Ans, Kind::Assignment, "Week 3 opdracht", t),
            "Software Ontwikkeling 1",
        );
        let event = in_course(
            item(Origin::Brightspace, Kind::Event, "Week 3 opdracht", t),
            "Basisconcepten ICT 1 (26/27)",
        );
        assert!(!same(&ans, &event));
        assert_eq!(merged(vec![ans, event]).len(), 2);
        // Ans and Brightspace name one course differently, but with a word in common
        let ans = in_course(
            item(Origin::Ans, Kind::Assignment, "DP18 - IP Plan", t),
            "TN ICT Propedeuse BC1 september  26/27",
        );
        let event = in_course(
            item(Origin::Brightspace, Kind::Event, "DP18 IP Plan", t),
            "Basisconcepten ICT 1 (26/27)",
        );
        assert!(same(&ans, &event));
    }

    #[test]
    fn an_item_takes_at_most_one_item_of_each_other_source() {
        let t = Some(1_797_000_000);
        let ans = item(Origin::Ans, Kind::Assignment, "DP18 IP Plan", t);
        let a = item(Origin::Brightspace, Kind::Event, "DP18 IP Plan", t);
        let b = item(
            Origin::Brightspace,
            Kind::Event,
            "Inleverpunt DP18 IP Plan",
            t,
        );
        let out = merged(vec![b, a, ans]);
        assert_eq!(out.len(), 2, "{out:#?}");
        let kept = out.iter().find(|i| i.source == Origin::Ans).unwrap();
        assert_eq!(kept.also.len(), 1);
    }

    fn event(id: u64, course: u64, link: &str) -> wh_brightspace::Event {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": "E", "course_id": course, "course": "C", "starts_at": null,
            "ends_at": null, "all_day": false, "location": null, "description": null,
            "link": link, "url": null
        }))
        .unwrap()
    }

    fn folder(id: u64, course: u64) -> wh_brightspace::Assignment {
        serde_json::from_value(serde_json::json!({
            "id": id, "course_id": course, "course": "C", "name": "F", "instructions": null,
            "due_at": null, "available_from": null, "available_until": null, "phase": "open",
            "past_due": false, "submitted_late": false, "note": null, "submission_type": "file",
            "group": false, "rule": null, "out_of": null, "attachments": [], "links": [],
            "state": "not_submitted", "submissions": [], "feedback": null
        }))
        .unwrap()
    }

    #[test]
    fn a_folder_event_is_matched_by_the_exact_folder_id() {
        let link = "/d2l/lms/dropbox/user/folder_submit_files.d2l?db=123&ou=202642";
        let events = vec![event(1, 202642, link)];
        assert_eq!(
            without_folder_events(events.clone(), &[folder(12, 202642)]).len(),
            1
        );
        assert_eq!(
            without_folder_events(events.clone(), &[folder(1234, 202642)]).len(),
            1
        );
        assert!(without_folder_events(events.clone(), &[folder(123, 202642)]).is_empty());
        // another course's folder of that id is not this event's
        assert_eq!(without_folder_events(events, &[folder(123, 7)]).len(), 1);
        let path = "/d2l/le/dropbox/202642/folders/123/view";
        assert!(
            without_folder_events(vec![event(2, 202642, path)], &[folder(123, 202642)]).is_empty()
        );
        assert_eq!(
            without_folder_events(vec![event(2, 202642, path)], &[folder(23, 202642)]).len(),
            1
        );
    }

    #[test]
    fn one_source_is_never_merged_with_itself_and_short_titles_never_match() {
        let t = Some(1_797_000_000);
        let a = item(Origin::Ans, Kind::Assignment, "DP1", t);
        let b = item(Origin::Brightspace, Kind::Event, "DP1", t);
        assert!(!same(&a, &b));
        let c = item(Origin::Ans, Kind::Assignment, "DP18 IP Plan", t);
        let d = item(Origin::Ans, Kind::Assignment, "DP18 IP Plan", t);
        assert_eq!(merged(vec![c, d]).len(), 2);
    }
}
