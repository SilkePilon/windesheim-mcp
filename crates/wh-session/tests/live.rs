//! Real-account check. Run after `windesheim-mcp login`:
//! `cargo test -p wh-session --features live --test live -- --nocapture`
#![cfg(feature = "live")]

use wh_auth::Endpoints;
use wh_session::{Config, KeyringStore, Paths, SessionManager, Source, SourceState};

#[tokio::test]
async fn every_source_is_active_after_login() {
    let paths = Paths::detect();
    let account = Config::load(&paths)
        .unwrap()
        .account()
        .expect("run `windesheim-mcp setup` first");
    let m = SessionManager::new(
        KeyringStore::default(),
        &paths.state_dir,
        Endpoints::default(),
        account,
    );
    for source in Source::ALL {
        m.ensure(source)
            .await
            .unwrap_or_else(|e| panic!("{source}: {e}"));
    }
    let status = m.status().await.unwrap();
    println!("{}", serde_json::to_string_pretty(&status).unwrap());
    assert!(
        status
            .sources
            .iter()
            .all(|s| s.state == SourceState::Active),
        "{status:?}"
    );
}
