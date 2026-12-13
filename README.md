<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/media/header-dark.png">
    <img src=".github/media/header-light.png" alt="Model Context Protocol + Windesheim" width="100%">
  </picture>
</h1>

<p align="center">
	<img alt="GitHub Release" src="https://img.shields.io/github/v/release/SilkePilon/windesheim-mcp?include_prereleases">
	<img alt="GitHub License" src="https://img.shields.io/github/license/SilkePilon/windesheim-mcp">
	<img alt="CI" src="https://img.shields.io/github/actions/workflow/status/SilkePilon/windesheim-mcp/ci.yml?branch=main&label=ci">
	<img alt="Rust 1.89+" src="https://img.shields.io/badge/rust-1.89%2B-CE422B?logo=rust">
</p>

<p align="center">
  <a href="#install">Install</a> |
  <a href="#add-it-to-your-client">Add to your client</a> |
  <a href="#logging-in">Logging in</a> |
  <a href="#privacy">Privacy</a> |
  <a href="#troubleshooting">Troubleshooting</a> |
  <a href="#development">Development</a>
</p>

---

An MCP server for Windesheim students. Claude, Cursor, OpenCode, T3 Code or any other MCP client can read your assignments, results and rubric feedback on Ans, your course content, grades and announcements on Brightspace, and your timetable and official results on mijn.windesheim.nl. It can download files, upload your work, and, only after you confirm, submit it.

One program, written in Rust. No browser, and no account anywhere except your own Windesheim one.

> Unofficial student project. Not affiliated with or endorsed by Windesheim, Ans or D2L. It uses your own account and does nothing you could not do in the browser yourself. Use it at your own risk.

![Tools checked on a real account](.github/media/features.svg)

Uploading and submitting have only run against a mock server so far, so your first real upload is also their first real test. They always ask you first.

## Install

**Claude Desktop:** download `windesheim-mcp-darwin.mcpb` (macOS) or `windesheim-mcp-win32-x86_64.mcpb` (Windows) from the [Releases](../../releases) page, open it, and fill in your student number (`s1234567`) and password. Then ask "log me in to Windesheim" in a chat.

**Everything else:** install the program. Use the newest version from the [Releases](../../releases) page in the URL.

```sh
# macOS and Linux
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/SilkePilon/windesheim-mcp/releases/download/v2.0.0-alpha.2/windesheim-mcp-installer.sh | sh
```

```powershell
# Windows (PowerShell)
powershell -ExecutionPolicy Bypass -c "irm https://github.com/SilkePilon/windesheim-mcp/releases/download/v2.0.0-alpha.2/windesheim-mcp-installer.ps1 | iex"
```

Then store your account and log in once:

```sh
windesheim-mcp setup     # student number + password (the password goes to the OS keychain)
windesheim-mcp login     # shows the number to enter in Microsoft Authenticator
```

## Add it to your client

Every client runs `windesheim-mcp serve`.

- **Claude Code:** `claude mcp add windesheim --scope user -- windesheim-mcp serve`
- **Cursor, T3 Code and other `mcpServers` configs:** `{ "mcpServers": { "windesheim": { "command": "windesheim-mcp", "args": ["serve"] } } }`
- **OpenCode** (`opencode.json`): `{ "mcp": { "windesheim": { "type": "local", "command": ["windesheim-mcp", "serve"] } } }`

If the server doesn't start in a desktop app, use the full path to the binary as `command` (`which windesheim-mcp`).

## Logging in

When a tool needs a login, the agent calls `login` and you get a two-digit number, in the chat and as a desktop notification. Enter it in Microsoft Authenticator. If your account uses a code instead, the client shows a code form, or the agent asks you for the code. The agent never needs your password.

Every client shares one encrypted session, so logging in once is enough for all of them. **Ans allows one session per student:** when the server logs in to Ans, the Ans tab in your browser is logged out, and the other way around.

After several ignored or failed 2FA requests, Microsoft blocks new ones for a while. Wait a quarter of an hour.

## Submitting is always confirmed

`ans_submit` and `bs_submit` only run after you confirm. Clients that can show forms ask you with a confirm button. In other clients a 4-digit confirmation code appears as a desktop notification, and you give it to the agent only if you agree. A Brightspace submission can't be withdrawn, and an Ans submit can't be undone. `ans_upload` runs without a code: an uploaded file is not submitted yet.

## Command line

Every read tool is also a command, with `--json` for scripts. `windesheim-mcp --help` lists them all.

```sh
windesheim-mcp deadlines --from 2026-12-07 --to 2026-12-20
windesheim-mcp ans result 1947974 --json
windesheim-mcp bs download topic/202642/1698579 --dir ~/Downloads
windesheim-mcp status    # which sources have a working session
windesheim-mcp doctor    # checks keychain, session and every source
```

## Privacy

The server only talks to Windesheim's login (`sts.windesheim.nl`, Microsoft and SURFconext), `ans.app`, `leren.windesheim.nl` and `mijn.windesheim.nl`. No telemetry and no server of mine in between.

- **Password:** in the OS keychain, or in `WINDESHEIM_PASSWORD` (how the Claude Desktop bundle passes it).
- **Session:** `session.bin` in the state dir, encrypted, readable only by you. The key is in the keychain, or in `session.key` when there is none.
- **Debug outlines:** only for login pages the server didn't recognise: the page's structure, without values, e-mail addresses or student numbers.

`windesheim-mcp doctor` prints the config and state dirs in use. `WINDESHEIM_CONFIG_DIR` and `WINDESHEIM_STATE_DIR` override them.

## Troubleshooting

- **"login required" again and again:** you probably have Ans open in a browser. Run `windesheim-mcp status`.
- **The login stops at an unknown page:** run `WINDESHEIM_DEBUG_LOGIN=1 windesheim-mcp login`. The error names the outline it saved; you can attach it to an [issue](../../issues) after looking it over.
- **"cannot be used without a browser":** make Microsoft Authenticator or an authenticator-app code your default method at <https://mysignins.microsoft.com/security-info>.
- **No keychain** (a server, a minimal Linux): set `WINDESHEIM_PASSWORD` in the client's config.
- **macOS asks for Keychain access after an update:** choose "Always Allow".

To uninstall, remove the server from your client, run `windesheim-mcp logout --forget-password`, and delete the binary and the dirs `doctor` prints.

## Development

Requires [Rust 1.89+](https://rustup.rs/).

```sh
git clone https://github.com/SilkePilon/windesheim-mcp.git
cd windesheim-mcp
cargo build --release
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

- The tests never touch your keychain or the real sites: the sites are mock servers and the pages anonymised fixtures. Read-only live tests run per crate with `--features live` after a `windesheim-mcp login`, for example `cargo test -p wh-ans --features live --test live -- --nocapture`. No automated test sends a write request.
- The [design](docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md) explains what each site does and why the code is the way it is.
- Pushing a version tag runs [`release.yml`](.github/workflows/release.yml) ([dist](https://github.com/axodotdev/cargo-dist)) for the binaries and installers, then [`mcpb.yml`](.github/workflows/mcpb.yml) for the `.mcpb` bundles and the MCP Registry.
- `node scripts/feature-map.mjs` redraws the feature map above from the tools in `crates/wh-mcp/src`; CI checks that it is up to date. `cd scripts && pnpm install && pnpm readme:header` redraws the header.

## License

[MIT](LICENSE)

<p align="center">
  <a href="https://github.com/SilkePilon/windesheim-mcp">GitHub</a> |
  <a href="https://github.com/SilkePilon/windesheim-mcp/issues">Issues</a> |
  <a href="https://github.com/SilkePilon/windesheim-mcp/releases">Releases</a>
</p>
