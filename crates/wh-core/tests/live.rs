//! Real-account check of the cross-source reads (GET requests and GraphQL queries only; the
//! "last seen" markers and the search index are written to a temporary directory, not to the
//! real state dir). Run by hand after `windesheim-mcp login`:
//! `cargo test -p wh-core --features live --test live -- --nocapture`
#![cfg(feature = "live")]

use std::sync::Arc;

use wh_ans::AnsClient;
use wh_auth::Endpoints;
use wh_brightspace::BsClient;
use wh_core::Core;
use wh_mijn::MijnClient;
use wh_session::{Config, KeyringStore, Paths, SessionManager};

#[tokio::test]
async fn every_cross_source_read_works_on_the_real_sites() {
    let paths = Paths::detect();
    let account = Config::load(&paths)
        .unwrap()
        .account()
        .expect("run `windesheim-mcp setup` first");
    let m = Arc::new(SessionManager::new(
        KeyringStore::default(),
        &paths.state_dir,
        Endpoints::default(),
        account,
    ));
    let scratch = tempfile::tempdir().unwrap();
    let c = Core::new(
        AnsClient::new(m.clone()),
        BsClient::new(m.clone()),
        MijnClient::new(m),
        scratch.path(),
    );
    let started = std::time::Instant::now();
    let d = c.deadlines(None, None).await.unwrap();
    for r in &d.gathered.runs {
        println!(
            "deadlines {} {}: {:?}",
            r.source.as_str(),
            r.part,
            r.failure
        );
    }
    println!(
        "{} deadline(s) in {:?}",
        d.gathered.items.len(),
        started.elapsed()
    );
    assert!(d.gathered.runs.iter().all(|r| r.failure.is_none()));
    let started = std::time::Instant::now();
    let w = c.whats_new(Some("2026-11-01")).await.unwrap();
    println!(
        "{} new item(s) in {:?}",
        w.gathered.items.len(),
        started.elapsed()
    );
    assert!(w.gathered.runs.iter().all(|r| r.failure.is_none()));
    let started = std::time::Instant::now();
    let s = c.search("datapunt", None).await.unwrap();
    println!(
        "{} match(es), index built in {:?}",
        s.total,
        started.elapsed()
    );
    assert!(s.runs.iter().all(|r| r.failure.is_none()));
}
