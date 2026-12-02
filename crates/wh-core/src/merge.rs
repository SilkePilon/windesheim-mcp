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

/// Two items name the same thing: the same moment (to the minute) and one title, as whole words,
/// within the other (at least 4 characters). Items of one source are never merged.
pub fn same(a: &Item, b: &Item) -> bool {
    if a.source == b.source {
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
/// source also lists is merged into one, with the other's reference in `also`.
pub fn merged(mut items: Vec<Item>) -> Vec<Item> {
    items.sort_by_key(rank);
    let mut out: Vec<Item> = Vec::new();
    for item in items {
        match out.iter_mut().find(|kept| same(kept, &item)) {
            Some(kept) => {
                kept.also.push(item.reference);
                kept.also.extend(item.also);
            }
            None => out.push(item),
        }
    }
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

/// Brightspace calendar events that belong to a listed dropbox folder (the folder's own due-date
/// event links to the folder): left out, the folder stays.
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
            !(link.contains("dropbox")
                && folders.iter().any(|f| {
                    Some(f.course_id) == e.course_id
                        && (link.contains(&format!("db={}", f.id))
                            || link.contains(&format!("/folders/{}", f.id))
                            || link.contains(&format!("/{}/", f.id)))
                }))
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
