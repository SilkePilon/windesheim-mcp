# windesheim-mcp v2 (in development)

Rust rewrite of windesheim-mcp: a browser-free MCP server that gives AI agents access to your own Windesheim
data on Ans, Brightspace and mijn.windesheim.nl.

Status: phase 1 (login, session, CLI). Not ready for use yet; the Python version is tagged `v1`.

Design: [docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md](docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md)

## Development

    cargo test --workspace
    cargo clippy --workspace --all-targets -- -D warnings
    cargo run -p windesheim-mcp -- --help

### Try the login (phase 1)

    cargo run -p windesheim-mcp -- setup     # student number + password (OS keychain)
    cargo run -p windesheim-mcp -- login     # approve the 2FA number in Microsoft Authenticator
    cargo run -p windesheim-mcp -- status
    cargo run -p windesheim-mcp -- doctor

Set `WINDESHEIM_DEBUG_LOGIN=1` to print one diagnostic line per login step (no secrets).
Live test (needs a prior login): `cargo test -p wh-session --features live --test live -- --nocapture`

Unofficial student project. Not affiliated with or endorsed by Windesheim, Ans or D2L.
