//! The local search index: built lazily per source, kept for 30 minutes, file names and titles
//! only.

mod common;

use common::{ans, brightspace, core, core_at, fixed_now, mijn, requests};
use wh_core::search::INDEX_SECS;
use wh_core::{DocKind, Origin};
use wiremock::MockServer;

fn later() -> i64 {
    fixed_now() + INDEX_SECS
}

#[tokio::test]
async fn the_index_is_built_once_and_finds_files_folders_and_assignments() {
    let server = MockServer::start().await;
    ans(&server).await;
    brightspace(&server).await;
    mijn(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let c = core(&server, dir.path());

    let s = c.search("ip-plan", None).await.unwrap();
    assert!(s.runs.iter().all(|r| r.failure.is_none()), "{:?}", s.runs);
    assert_eq!(s.built.len(), 3);
    let file = s
        .hits
        .iter()
        .find(|h| h.doc.kind == DocKind::File)
        .expect("the IP-plan file");
    assert_eq!(file.doc.title, "Datapunt 18 IP-plan - Opdracht");
    assert!(
        file.doc.reference.starts_with("topic/202642/"),
        "{:?}",
        file.doc
    );
    assert_eq!(
        file.doc.path,
        vec![
            "September 26/27",
            "📩 Infrastructuur (IN)",
            "Week 2",
            "Datapunten"
        ]
    );
    assert!(s.hits.iter().any(|h| h.doc.source == Origin::Ans));

    // fresh: answered from the index file without a request
    let before = requests(&server).await;
    let s = c.search("Autobiografie", None).await.unwrap();
    assert_eq!(requests(&server).await, before);
    assert!(s.runs.is_empty());
    assert_eq!(s.hits[0].doc.kind, DocKind::Dropbox);
    assert_eq!(s.hits[0].doc.reference, "brightspace:folder/202642/179670");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join(wh_core::search::FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // another process (same state dir) uses the same index
    let other = core(&server, dir.path());
    let s = other
        .search("casusbeschrijving", Some(&[Origin::Brightspace]))
        .await
        .unwrap();
    assert_eq!(requests(&server).await, before);
    assert_eq!(s.total, 1);

    // stale after 30 minutes: only the searched source is read again
    let s = core_at(&server, dir.path(), later)
        .search("voorbeeldnieuws", Some(&[Origin::Mijn]))
        .await
        .unwrap();
    assert!(s.runs.iter().all(|r| r.source == Origin::Mijn));
    assert_eq!(s.runs.len(), 1);
    assert_eq!(s.total, 2);
}

#[tokio::test]
async fn a_source_that_fails_is_reported_and_others_are_searched() {
    let server = MockServer::start().await;
    // Ans answers 404 everywhere
    brightspace(&server).await;
    mijn(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let s = core(&server, dir.path())
        .search("layer3", None)
        .await
        .unwrap();
    let failed: Vec<Origin> = s
        .runs
        .iter()
        .filter(|r| r.failure.is_some())
        .map(|r| r.source)
        .collect();
    assert_eq!(failed, vec![Origin::Ans]);
    assert!(!s.built.contains_key(&Origin::Ans));
    assert!(s.hits.iter().all(|h| h.doc.source == Origin::Brightspace));
    assert!(s.total >= 2, "{:#?}", s.hits);
    assert!(core(&server, dir.path()).search("  ", None).await.is_err());
}

#[tokio::test]
async fn a_course_whose_content_cannot_be_read_is_left_out_with_a_note() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("{}/202642/content/toc", common::LE)))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .mount(&server)
        .await;
    brightspace(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let s = core(&server, dir.path())
        .search("Autobiografie", Some(&[Origin::Brightspace]))
        .await
        .unwrap();
    // the folders and announcements of the course are still indexed
    assert_eq!(s.hits[0].doc.kind, DocKind::Dropbox);
    assert!(s.built.contains_key(&Origin::Brightspace));
    let failed: Vec<&str> = s
        .runs
        .iter()
        .filter(|r| r.failure.is_some())
        .map(|r| r.part)
        .collect();
    assert_eq!(failed, vec!["content"]);
    assert!(
        s.notes
            .iter()
            .any(|n| n.contains("Basisconcepten ICT 1") && n.contains("left out")),
        "{:?}",
        s.notes
    );
}

fn five_minutes_later() -> i64 {
    fixed_now() + wh_core::search::RETRY_SECS
}

#[tokio::test]
async fn a_failed_rebuild_is_not_tried_again_for_five_minutes() {
    let server = MockServer::start().await;
    // Ans answers 404 everywhere
    mijn(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let s = core(&server, dir.path())
        .search("voorbeeldnieuws", Some(&[Origin::Ans, Origin::Mijn]))
        .await
        .unwrap();
    assert!(
        s.runs
            .iter()
            .any(|r| r.source == Origin::Ans && r.failure.is_some())
    );
    // at once again (another process, same state dir): Ans is not read, and the answer says so
    let before = requests(&server).await;
    let s = core(&server, dir.path())
        .search("voorbeeldnieuws", Some(&[Origin::Ans, Origin::Mijn]))
        .await
        .unwrap();
    assert_eq!(requests(&server).await, before);
    assert!(s.runs.is_empty(), "{:?}", s.runs);
    assert!(
        s.notes
            .iter()
            .any(|n| n.starts_with("ans:") && n.contains("failed")),
        "{:?}",
        s.notes
    );
    assert_eq!(s.total, 2);
    // five minutes later Ans is tried again
    let s = core_at(&server, dir.path(), five_minutes_later)
        .search("voorbeeldnieuws", Some(&[Origin::Ans]))
        .await
        .unwrap();
    assert!(requests(&server).await > before);
    assert!(s.runs.iter().any(|r| r.source == Origin::Ans));
}

#[tokio::test]
async fn the_mijn_index_does_not_ask_for_personal_messages() {
    let server = MockServer::start().await;
    mijn(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let s = core(&server, dir.path())
        .search("voorbeeldnieuws", Some(&[Origin::Mijn]))
        .await
        .unwrap();
    assert_eq!(s.total, 2);
    let asked: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect();
    assert!(
        !asked
            .iter()
            .any(|b| b.contains("query Messages") || b.contains("query Me {")),
        "{asked:?}"
    );
}
