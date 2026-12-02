//! Real-account read check of every mijn.windesheim read, GraphQL queries only. Run by hand after
//! `windesheim-mcp login`:
//! `cargo test -p wh-mijn --features live --test live -- --nocapture`
#![cfg(feature = "live")]

use std::sync::Arc;

use wh_auth::Endpoints;
use wh_mijn::{Answer, MijnClient};
use wh_session::{Config, KeyringStore, Paths, SessionManager};

fn client() -> MijnClient<KeyringStore> {
    let paths = Paths::detect();
    let account = Config::load(&paths)
        .unwrap()
        .account()
        .expect("run `windesheim-mcp setup` first");
    MijnClient::new(Arc::new(SessionManager::new(
        KeyringStore::default(),
        &paths.state_dir,
        Endpoints::default(),
        account,
    )))
}

fn value<T>(what: &str, answer: Answer<T>) -> T {
    answer.result.unwrap_or_else(|e| panic!("{what}: {e}"))
}

#[tokio::test]
async fn every_mijn_read_works_on_the_real_site() {
    let c = client();
    let schedule = value("schedule", c.schedule(None, None).await.unwrap());
    println!(
        "schedule {}..{}: {} entries, unknown kinds {:?}",
        schedule.from,
        schedule.to,
        schedule.activities.len(),
        schedule.unknown_kinds
    );
    let studies = value("study progress", c.study_progress().await.unwrap());
    assert!(!studies.is_empty(), "no study");
    println!("{} study/studies", studies.len());
    let results = value("official results", c.official_results(None).await.unwrap());
    println!(
        "{} course(s), {} test result(s), {} latest",
        results.courses.len(),
        results.tests.len(),
        results.latest.len()
    );
    let news = value("news", c.news(None, None).await.unwrap());
    println!(
        "{} news item(s), announcements and messages",
        news.items.len()
    );
}
