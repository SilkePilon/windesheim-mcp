# windesheim-mcp v2 (in development)

Rust rewrite of windesheim-mcp: a browser-free MCP server that gives AI agents access to your own Windesheim
data on Ans, Brightspace and mijn.windesheim.nl.

Status: phase 1 (login, session, CLI). Not ready for use yet; the Python version is tagged `v1`.

Design: [docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md](docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md)

## Development

    cargo test --workspace
    cargo clippy --workspace --all-targets -- -D warnings
    cargo run -p windesheim-mcp -- --help

Unofficial student project. Not affiliated with or endorsed by Windesheim, Ans or D2L.
