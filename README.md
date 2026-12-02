# windesheim-mcp v2 (in development)

Rust rewrite of windesheim-mcp: a browser-free MCP server that gives AI agents access to your own Windesheim
data on Ans, Brightspace and mijn.windesheim.nl.

Status: phase 5 (login with every 2FA variant, session, CLI, MCP server with session, Ans,
Brightspace and mijn.windesheim tools, cross-source overview tools and prompts). Not ready for use yet; the Python version is tagged `v1`.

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

### Use it from an AI client

After `setup`, register the server with your client; it runs `windesheim-mcp serve` over stdio:

    claude mcp add windesheim -- windesheim-mcp serve

or in a JSON client config:

    { "mcpServers": { "windesheim": { "command": "windesheim-mcp", "args": ["serve"] } } }

Tools: `login`, `login_wait`, `login_code`, `status`, `logout`; Ans: `ans_courses`,
`ans_assignments`, `ans_result`, `ans_download`, and the confirmed writes `ans_upload` and
`ans_submit` (the student confirms a summary in a form, or, without form support, reads a
confirmation code from a desktop notification and gives it to the agent as `confirm_token`);
Brightspace: `bs_courses`, `bs_content`, `bs_assignments`, `bs_grades`, `bs_announcements`,
`bs_calendar`, `bs_download`, and the confirmed write `bs_submit` (a dropbox submission);
mijn.windesheim: `schedule`, `study_progress`, `official_results`, `mijn_news`; across sources:
`deadlines`, `whats_new`, `search` (each reports per source whether it could be read); prompts:
`weekplanning`, `feedback_samenvatting`.

### Ans from the command line

    cargo run -p windesheim-mcp -- ans courses
    cargo run -p windesheim-mcp -- ans assignments --status open
    cargo run -p windesheim-mcp -- ans result 1947974 --json
    cargo run -p windesheim-mcp -- ans download 30000001 --dir ~/Downloads

`--json` prints the same JSON as the MCP tool. Uploading and submitting are MCP-only (they need the
confirmation step).

### Brightspace from the command line

    cargo run -p windesheim-mcp -- bs courses
    cargo run -p windesheim-mcp -- bs content 202642 --path "Casusinformatie"
    cargo run -p windesheim-mcp -- bs assignments --json
    cargo run -p windesheim-mcp -- bs grades
    cargo run -p windesheim-mcp -- bs announcements --since 2026-11-01
    cargo run -p windesheim-mcp -- bs calendar --from 2026-12-01 --to 2026-12-31
    cargo run -p windesheim-mcp -- bs download topic/202642/1698579 --dir ~/Downloads

Files are named by the `download` reference the other commands print. Submitting is MCP-only.

### mijn.windesheim from the command line

    cargo run -p windesheim-mcp -- mijn schedule --from 2026-12-07 --to 2026-12-13
    cargo run -p windesheim-mcp -- mijn progress
    cargo run -p windesheim-mcp -- mijn results --course ICTBC1 --json
    cargo run -p windesheim-mcp -- mijn news --kind message --since 2026-11-01

### Across sources from the command line

    cargo run -p windesheim-mcp -- deadlines --from 2026-12-07 --to 2026-12-20
    cargo run -p windesheim-mcp -- whats-new            # moves the "last seen" markers
    cargo run -p windesheim-mcp -- whats-new --since 2026-11-01 --json
    cargo run -p windesheim-mcp -- search "ip plan" --source brightspace

`whats-new` keeps its markers in `whats_new.json` and `search` its index in `search-index.json`, both
in the state dir (owner-only); an unreadable `whats_new.json` is moved aside to
`whats_new.json.broken-<time>` and the answer says the markers were reset. The index is rebuilt per
source after 30 minutes (after a failed rebuild not before 5 minutes). Ans results carry a date only;
a result already shown is not shown again (with `--since` it is). A source that cannot be read is
named on stderr; the others still print. Item references like `ans:assignment/1947974` are taken by
`ans_result` as they are.

### Live tests

Read-only, need a prior login:

    cargo test -p wh-session --features live --test live -- --nocapture
    cargo test -p wh-ans --features live --test live -- --nocapture
    cargo test -p wh-brightspace --features live --test live -- --nocapture
    cargo test -p wh-mijn --features live --test live -- --nocapture
    cargo test -p wh-core --features live --test live -- --nocapture

No automated test ever sends a write request to Ans or Brightspace; uploads and submits are tested
against a mock server only; they are verified on the student's first real use, always behind a
confirmation. Group-folder submissions on Brightspace are not supported yet (`bs_submit` refuses them).

Unofficial student project. Not affiliated with or endorsed by Windesheim, Ans or D2L.
