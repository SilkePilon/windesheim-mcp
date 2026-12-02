//! The release files (`mcpb/manifest.json`, `server.json`) agree with the server: same version,
//! same tools, the credentials mapped to the env vars the server reads (spec §8).

use rmcp::ServiceExt;
use serde_json::Value;
use wh_mcp::{ServerOptions, WhServer};

const REPO: &str = "https://github.com/SilkePilon/windesheim-mcp";

fn read_json(rel: &str) -> Value {
    let p = format!("{}/../../{rel}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{p}: {e}"))
}

/// Tool and prompt names of a server without an account (nothing is contacted).
async fn server_names() -> (Vec<String>, Vec<String>) {
    let (server_io, client_io) = tokio::io::duplex(64 * 1024);
    let server = WhServer::new(
        Err(wh_mcp::server::NO_ACCOUNT.to_owned()),
        ServerOptions {
            notify: false,
            ..ServerOptions::default()
        },
    );
    tokio::spawn(async move {
        let running = server.serve(server_io).await.unwrap();
        let _ = running.waiting().await;
    });
    let client = ().serve(client_io).await.unwrap();
    let mut tools: Vec<String> = client
        .list_all_tools()
        .await
        .unwrap()
        .iter()
        .map(|t| t.name.to_string())
        .collect();
    let mut prompts: Vec<String> = client
        .list_all_prompts()
        .await
        .unwrap()
        .iter()
        .map(|p| p.name.to_string())
        .collect();
    client.cancel().await.unwrap();
    tools.sort();
    prompts.sort();
    (tools, prompts)
}

fn names(list: &Value) -> Vec<String> {
    let mut v: Vec<String> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    v.sort();
    v
}

#[tokio::test]
async fn mcpb_manifest_lists_the_servers_tools_and_maps_the_credentials() {
    let m = read_json("mcpb/manifest.json");
    assert_eq!(m["manifest_version"], "0.4");
    assert_eq!(m["name"], "windesheim-mcp");
    assert_eq!(m["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(m["server"]["type"], "binary");
    assert_eq!(m["server"]["entry_point"], "server/windesheim-mcp");
    let config = &m["server"]["mcp_config"];
    assert_eq!(config["command"], "${__dirname}/server/windesheim-mcp");
    assert_eq!(config["args"], serde_json::json!(["serve"]));
    assert_eq!(
        config["env"]["WINDESHEIM_ACCOUNT"],
        "${user_config.student_number}"
    );
    assert_eq!(
        config["env"]["WINDESHEIM_PASSWORD"],
        "${user_config.password}"
    );
    assert_eq!(
        config["platform_overrides"]["win32"]["command"],
        "${__dirname}/server/windesheim-mcp.exe"
    );
    let user = &m["user_config"];
    assert_eq!(user["student_number"]["type"], "string");
    assert_eq!(user["student_number"]["required"], true);
    assert_eq!(user["password"]["type"], "string");
    assert_eq!(user["password"]["sensitive"], true);
    assert_eq!(user["password"]["required"], true);

    let (tools, prompts) = server_names().await;
    assert_eq!(names(&m["tools"]), tools);
    for t in m["tools"].as_array().unwrap() {
        let d = t["description"].as_str().unwrap_or_default();
        assert!(!d.is_empty(), "{t}");
    }
    // The prompts take arguments and are built by the server; the manifest only says so.
    assert_eq!(m["prompts_generated"], true);
    assert!(m.get("prompts").is_none());
    assert_eq!(prompts, ["feedback_samenvatting", "weekplanning"]);
}

#[test]
fn server_json_points_at_this_versions_bundles() {
    let s = read_json("server.json");
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(s["name"], "io.github.SilkePilon/windesheim-mcp");
    assert_eq!(s["version"], version);
    assert_eq!(s["repository"]["url"], REPO);
    assert!(s["description"].as_str().unwrap().len() <= 100);
    let packages = s["packages"].as_array().unwrap();
    assert!(!packages.is_empty());
    let prefix = format!("{REPO}/releases/download/v{version}/windesheim-mcp-");
    for p in packages {
        assert_eq!(p["registryType"], "mcpb", "{p}");
        assert_eq!(p["transport"]["type"], "stdio", "{p}");
        let id = p["identifier"].as_str().unwrap();
        assert!(id.starts_with(&prefix) && id.ends_with(".mcpb"), "{id}");
        assert!(p.get("fileSha256").is_some(), "{p}");
    }
}
