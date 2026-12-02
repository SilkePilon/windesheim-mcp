//! The local search index: built lazily per source, kept for 30 minutes, file names and titles
//! only.

mod common;

use common::{ans, brightspace, core, core_at, fixed_now, mijn, requests};
use wh_core::search::{FILE, INDEX_SECS};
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
        let mode = std::fs::metadata(dir.path().join(FILE))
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
