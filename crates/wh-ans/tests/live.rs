//! Real-account read check of every Ans parser, GET requests only. Run by hand after
//! `windesheim-mcp login`:
//! `cargo test -p wh-ans --features live --test live -- --nocapture`
//! When Ans ended the session (the student logged in to Ans in a browser), the client logs in
//! again without 2FA, which ends that browser session: the test prints a note when it happened.
#![cfg(feature = "live")]

use std::sync::Arc;

use wh_ans::{AnsClient, Answer, ResultState};
use wh_auth::Endpoints;
use wh_session::{Config, KeyringStore, Paths, Renewal, SessionManager};

fn client() -> AnsClient<KeyringStore> {
    let paths = Paths::detect();
    let account = Config::load(&paths)
        .unwrap()
        .account()
        .expect("run `windesheim-mcp setup` first");
    AnsClient::new(Arc::new(SessionManager::new(
        KeyringStore::default(),
        &paths.state_dir,
        Endpoints::default(),
        account,
    )))
}

fn value<T>(what: &str, answer: Answer<T>) -> T {
    if answer.renewal == Renewal::SilentAnsRelogin {
        println!("note: {what}: Ans was logged in again (the browser session ended)");
    }
    answer.result.unwrap_or_else(|e| panic!("{what}: {e}"))
}

#[tokio::test]
async fn every_ans_read_works_on_the_real_site() {
    let c = client();
    let courses = value("courses", c.courses(None).await.unwrap());
    assert!(!courses.is_empty(), "no courses");
    let assignments = value("assignments", c.find_assignments(None).await.unwrap());
    println!(
        "{} courses, {} assignments",
        courses.len(),
        assignments.len()
    );
    assert!(
        assignments.iter().all(|a| a.ends_at.is_some()),
        "unreadable dates"
    );
    let feed = value("results feed", c.results_feed(None).await.unwrap());
    println!(
        "results feed: {} entries, older: {:?}",
        feed.entries.len(),
        feed.older
    );
    let week = value("schedule", c.schedule(None).await.unwrap());
    println!("schedule {}: {} items", week.week, week.items.len());
    let mut states = Vec::new();
    for a in assignments.iter().take(8) {
        let r = value(&format!("result {}", a.id), c.result(a.id).await.unwrap());
        states.push((a.id, r.state));
        if r.state == ResultState::Graded {
            let detail = r.result.as_ref().unwrap();
            assert!(
                detail
                    .questions
                    .iter()
                    .all(|q| q.chosen_level.is_some() || q.levels.is_empty())
            );
        }
    }
    println!("states: {states:?}");
}
