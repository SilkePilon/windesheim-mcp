//! `deadlines` and `whats_new` against all three sources on one mock server.

mod common;

use common::{ans, brightspace, core, hits, mijn};
use wh_core::{Kind, Origin};
use wiremock::MockServer;

#[tokio::test]
async fn deadlines_merge_every_source_in_time_order() {
    let server = MockServer::start().await;
    ans(&server).await;
    brightspace(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let c = core(&server, dir.path());
    let d = c
        .deadlines(Some("2026-10-01"), Some("2027-01-31"))
        .await
        .unwrap();
    assert_eq!(
        (d.from.as_str(), d.to.as_str()),
        ("2026-10-01", "2027-01-31")
    );
    let runs: Vec<(Origin, &str, bool)> = d
        .gathered
        .runs
        .iter()
        .map(|r| (r.source, r.part, r.failure.is_none()))
        .collect();
    assert_eq!(
        runs,
        vec![
            (Origin::Ans, "assignments", true),
            (Origin::Brightspace, "assignments", true),
            (Origin::Brightspace, "calendar", true),
        ]
    );
    let items = &d.gathered.items;
    assert!(items.iter().any(|i| i.kind == Kind::Assignment));
    assert!(items.iter().any(|i| i.kind == Kind::Dropbox));
    assert!(items.iter().any(|i| i.kind == Kind::Event));
    assert!(
        items.windows(2).all(|w| w[0].at_unix <= w[1].at_unix),
        "{items:#?}"
    );
    assert!(items.iter().all(|i| i.at_unix.is_some()));
    // the default range is today and the next 13 days, read again from the kept lists
    let before = hits(&server, "/universities/178/courses").await;
    let d = c.deadlines(None, None).await.unwrap();
    assert_eq!(
        (d.from.as_str(), d.to.as_str()),
        ("2026-12-02", "2026-12-15")
    );
    assert_eq!(hits(&server, "/universities/178/courses").await, before);
    assert!(c.deadlines(Some("morgen"), None).await.is_err());
}

#[tokio::test]
async fn a_failing_source_is_reported_and_the_others_still_count() {
    let server = MockServer::start().await;
    // no Ans pages: Ans answers 404
    brightspace(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let d = core(&server, dir.path())
        .deadlines(Some("2026-10-01"), Some("2027-01-31"))
        .await
        .unwrap();
    let ans_run = &d.gathered.runs[0];
    assert_eq!(ans_run.source, Origin::Ans);
    assert!(ans_run.failure.is_some());
    assert!(!ans_run.failure.as_ref().unwrap().login_required());
    assert!(d.gathered.runs[1..].iter().all(|r| r.failure.is_none()));
    assert!(
        d.gathered
            .items
            .iter()
            .all(|i| i.source == Origin::Brightspace)
    );
    assert!(!d.gathered.items.is_empty());
}

#[tokio::test]
async fn whats_new_remembers_what_it_showed() {
    let server = MockServer::start().await;
    ans(&server).await;
    brightspace(&server).await;
    mijn(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let c = core(&server, dir.path());
    let first = c.whats_new(None).await.unwrap();
    assert!(first.marked.values().all(|m| *m) && first.marked.len() == 3);
    assert_eq!(
        first.first_look,
        [Origin::Ans, Origin::Brightspace, Origin::Mijn].into()
    );
    // the result in Ans' feed names its assignment (the id `ans_result` takes)
    let result = first
        .gathered
        .items
        .iter()
        .find(|i| i.kind == Kind::Result)
        .unwrap();
    assert_eq!(result.reference, "ans:assignment/1947974");
    assert!(
        result.detail.as_deref().unwrap().contains("10000001"),
        "{result:?}"
    );
    // first look: one week back
    assert_eq!(first.since[&Origin::Ans], "2026-11-25T09:30");
    assert!(
        first.gathered.runs.iter().all(|r| r.failure.is_none()),
        "{:?}",
        first.gathered.runs
    );
    let kinds: Vec<Kind> = first.gathered.items.iter().map(|i| i.kind).collect();
    // the first look lists assignments only to remember them
    assert!(!kinds.contains(&Kind::NewAssignment), "{kinds:?}");
    assert!(kinds.contains(&Kind::OfficialResult), "{kinds:?}");
    assert!(kinds.contains(&Kind::Result), "{kinds:?}");
    assert!(kinds.contains(&Kind::Announcement), "{kinds:?}");
    assert!(
        first
            .gathered
            .items
            .windows(2)
            .all(|w| w[0].at_unix >= w[1].at_unix),
        "newest first"
    );
    let seen = wh_core::Seen::load(dir.path());
    assert_eq!(seen.last(Origin::Mijn), Some(common::fixed_now()));
    assert!(seen.ans_assignments.as_ref().is_some_and(|s| !s.is_empty()));

    // the second look starts at the markers: nothing of the week before comes back, also not
    // the Ans result of today (its feed has dates only; its id was remembered)
    let second = c.whats_new(None).await.unwrap();
    assert_eq!(second.since[&Origin::Mijn], "2026-12-02T09:30");
    assert!(
        second
            .gathered
            .items
            .iter()
            .all(|i| i.source == Origin::Ans && i.kind == Kind::Result),
        "{:#?}",
        second.gathered.items
    );
    assert!(
        second.gathered.items.is_empty(),
        "{:#?}",
        second.gathered.items
    );
    assert!(second.first_look.is_empty());
    assert!(second.marked.values().all(|m| *m));

    // `since` looks further back and leaves the markers alone
    let back = c.whats_new(Some("2026-11-01")).await.unwrap();
    assert!(back.marked.values().all(|m| !*m));
    // a look with `since` shows the result again
    assert!(back.gathered.items.iter().any(|i| i.kind == Kind::Result));
    assert_eq!(back.since[&Origin::Brightspace], "2026-11-01T00:00");
    assert_eq!(
        wh_core::Seen::load(dir.path()).last(Origin::Mijn),
        Some(common::fixed_now())
    );
}

#[tokio::test]
async fn a_new_folder_is_reported_once() {
    let server = MockServer::start().await;
    ans(&server).await;
    brightspace(&server).await;
    mijn(&server).await;
    let dir = tempfile::tempdir().unwrap();
    // the folder list of last time lacked 179674; a look with `since` does not store the list
    let seen = wh_core::Seen {
        bs_folders: Some([179670, 179672, 179673].into()),
        ..Default::default()
    };
    seen.save(dir.path()).unwrap();
    core(&server, dir.path())
        .whats_new(Some("2026-11-01"))
        .await
        .unwrap();
    assert_eq!(wh_core::Seen::load(dir.path()), seen);
    let out = core(&server, dir.path()).whats_new(None).await.unwrap();
    let new: Vec<&str> = out
        .gathered
        .items
        .iter()
        .filter(|i| i.kind == Kind::NewAssignment)
        .map(|i| i.reference.as_str())
        .collect();
    assert_eq!(new, vec!["brightspace:folder/202642/179674"]);
    // reported once: the list is stored
    let again = core(&server, dir.path()).whats_new(None).await.unwrap();
    assert!(
        !again
            .gathered
            .items
            .iter()
            .any(|i| i.kind == Kind::NewAssignment)
    );
}

#[tokio::test]
async fn a_kept_list_is_still_reported_with_its_time_and_invalidate_forgets_it() {
    let server = MockServer::start().await;
    ans(&server).await;
    brightspace(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let c = core(&server, dir.path());
    let first = c.deadlines(None, None).await.unwrap();
    assert!(first.gathered.runs.iter().all(|r| r.cached_at.is_none()));
    let second = c.deadlines(None, None).await.unwrap();
    let runs: Vec<(Origin, &str, Option<i64>)> = second
        .gathered
        .runs
        .iter()
        .map(|r| (r.source, r.part, r.cached_at))
        .collect();
    assert_eq!(
        runs,
        vec![
            (Origin::Ans, "assignments", Some(common::fixed_now())),
            (
                Origin::Brightspace,
                "assignments",
                Some(common::fixed_now())
            ),
            (Origin::Brightspace, "calendar", None),
        ]
    );
    // a clone shares the kept lists; after a write they are read again
    let before = hits(&server, "/universities/178/courses").await;
    c.clone().invalidate();
    let third = c.deadlines(None, None).await.unwrap();
    assert!(third.gathered.runs.iter().all(|r| r.cached_at.is_none()));
    assert_eq!(hits(&server, "/universities/178/courses").await, before + 1);
}

#[tokio::test]
async fn broken_markers_are_reset_and_said_so() {
    let server = MockServer::start().await;
    ans(&server).await;
    brightspace(&server).await;
    mijn(&server).await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(wh_core::seen::FILE), "not json").unwrap();
    let out = core(&server, dir.path()).whats_new(None).await.unwrap();
    assert!(
        out.gathered.notes.iter().any(|n| n.contains("reset")),
        "{:?}",
        out.gathered.notes
    );
    assert_eq!(out.since[&Origin::Ans], "2026-11-25T09:30");
    // the new markers were saved
    assert_eq!(
        wh_core::Seen::load(dir.path()).last(Origin::Ans),
        Some(common::fixed_now())
    );
}

#[cfg(unix)]
#[tokio::test]
async fn markers_that_cannot_be_saved_are_not_called_marked() {
    use std::os::unix::fs::PermissionsExt;
    let server = MockServer::start().await;
    ans(&server).await;
    brightspace(&server).await;
    mijn(&server).await;
    let session = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::set_permissions(state.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let m = common::manager(&server, session.path());
    let c = wh_core::Core::new(
        wh_ans::AnsClient::new(m.clone()),
        wh_brightspace::BsClient::new(m.clone()).with_clock(common::fixed_now),
        wh_mijn::MijnClient::new(m).with_clock(common::fixed_now),
        state.path(),
    )
    .with_clock(common::fixed_now);
    let out = c.whats_new(None).await;
    std::fs::set_permissions(state.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let out = out.unwrap();
    assert!(out.marked.values().all(|m| !*m), "{:?}", out.marked);
    assert!(
        out.gathered
            .notes
            .iter()
            .any(|n| n.contains("could not be saved")),
        "{:?}",
        out.gathered.notes
    );
}
