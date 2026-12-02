//! Real-account read check of every Brightspace read, GET requests only (no submission, nothing
//! marked). Run by hand after `windesheim-mcp login`:
//! `cargo test -p wh-brightspace --features live --test live -- --nocapture`
#![cfg(feature = "live")]

use std::sync::Arc;

use wh_auth::Endpoints;
use wh_brightspace::{Answer, BsClient, Item};
use wh_session::{Config, KeyringStore, Paths, SessionManager};

fn client() -> BsClient<KeyringStore> {
    let paths = Paths::detect();
    let account = Config::load(&paths)
        .unwrap()
        .account()
        .expect("run `windesheim-mcp setup` first");
    BsClient::new(Arc::new(SessionManager::new(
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
async fn every_brightspace_read_works_on_the_real_site() {
    let c = client();
    let courses = value("courses", c.courses(false).await.unwrap());
    assert!(!courses.is_empty(), "no active courses");
    let course = courses[0].id.to_string();
    let content = value("content", c.content(&course, None).await.unwrap());
    println!(
        "{} course(s); {:?}: {} top module(s)",
        courses.len(),
        content.course,
        content.modules.len()
    );
    let assignments = value("assignments", c.assignments(None).await.unwrap());
    println!(
        "{} folder(s), {} with a submission",
        assignments.len(),
        assignments
            .iter()
            .filter(|a| !a.submissions.is_empty())
            .count()
    );
    let grades = value("grades", c.grades(None).await.unwrap());
    for g in &grades {
        println!(
            "grades {:?}: available {} ({})",
            g.course,
            g.available,
            g.grades.len()
        );
    }
    let news = value("announcements", c.announcements(None, None).await.unwrap());
    println!("{} announcement(s)", news.len());
    let events = value("calendar", c.calendar(None, None).await.unwrap());
    println!("{} event(s) in the next 28 days", events.len());

    // one file topic, into a temporary directory
    fn first_file(m: &[wh_brightspace::ContentModule]) -> Option<String> {
        m.iter().find_map(|m| {
            m.topics
                .iter()
                .find_map(|t| t.download.clone())
                .or_else(|| first_file(&m.modules))
        })
    }
    if let Some(item) = first_file(&content.modules) {
        let dir = tempfile::tempdir().unwrap();
        let item: Item = item.parse().unwrap();
        let file = value("download", c.download(item, dir.path()).await.unwrap());
        println!("downloaded {:?}: {} bytes", file.file_name, file.size_bytes);
        assert!(file.size_bytes > 0);
    }
}
