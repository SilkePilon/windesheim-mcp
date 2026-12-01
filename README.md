# windesheim-mcp v2 (in development)

Rust rewrite of windesheim-mcp: a browser-free MCP server that gives AI agents access to your own Windesheim
data on Ans, Brightspace and mijn.windesheim.nl.

Status: phase 2a (login with every 2FA variant, session, CLI, MCP server with session tools). Not
ready for use yet; the Python version is tagged `v1`.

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

Set `WINDESHEIM_DEBUG_LOGIN=1` to print one diagnostic line per login step (no secrets). When a login
page is not recognised, a redacted copy is saved in the state dir under `debug/` and the error names
the file.

### Use it from an AI client (phase 2a: session tools only)

After `setup`, register the server with your client; it runs `windesheim-mcp serve` over stdio:

    claude mcp add windesheim -- windesheim-mcp serve

or in a JSON client config:

    { "mcpServers": { "windesheim": { "command": "windesheim-mcp", "args": ["serve"] } } }

Tools: `login`, `login_wait`, `login_code`, `status`, `logout`.

### Live test

Live test (needs a prior login): `cargo test -p wh-session --features live --test live -- --nocapture`

Unofficial student project. Not affiliated with or endorsed by Windesheim, Ans or D2L.
