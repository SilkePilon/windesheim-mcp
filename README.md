# windesheim-mcp

Your own Windesheim data in your AI agent: Ans, Brightspace and mijn.windesheim.nl.

It is an MCP server. You install one program, log in once with your normal Windesheim account
and your 2FA, and then Claude, Cursor, OpenCode, T3 Code or any other MCP client can read your
assignments, results and rubric feedback, course content, grades, timetable and announcements,
download files, and, only after you confirm, upload and submit your work.

Written in Rust. No browser, no Python, no account anywhere except your own Windesheim one.

> Unofficial student project. Not affiliated with or endorsed by Windesheim, Ans or D2L. It uses
> your own account and does nothing you could not do in the browser yourself. Use it at your own
> risk.

**Where this is:** version 2, a rewrite of the Python version (still tagged `v1`). Reading works
and has been checked against a real first-year student account. Writing (uploading and
submitting) has never been run against the real sites: it is tested against a mock server only,
so your first real upload is also its first real test. It always asks you first. Details below.

## Status

| Part | How it is verified |
| ---- | ------------------ |
| Login with 2FA number matching (Microsoft Authenticator) | Live, real account |
| Login with a code (authenticator app, hardware token), text message or phone call, and the Microsoft (Entra) 2FA page | Mock pages only |
| FIDO2 security keys, SURFsecureID (employee accounts) | Not supported; the login stops and says so |
| Reading Ans, Brightspace, mijn.windesheim and the cross-source tools | Live read-only tests on one student account, plus tests on anonymised pages |
| `ans_upload`, `ans_submit`, `bs_submit` | Mock server only; never run live |
| Brightspace group folders | Not supported; `bs_submit` refuses them |
| Release binaries | Linux x86_64 (static) built and started locally, Linux arm64 cross-built locally; macOS and Windows are built by CI only (the tests run on all three) |
| `.mcpb` bundles, release and registry workflows | Only the Linux bundles were packed and validated locally; no bundle has been installed in Claude Desktop yet. The macOS and Windows bundles and the release and registry workflows have never run |

The sites change without notice. When a page does not look the way the server expects, it stops
with an error rather than guessing, and the login saves an outline of the page for debugging (see
[Troubleshooting](#troubleshooting)).

## How it works

```
AI client ──stdio──▶ windesheim-mcp serve ──HTTPS──▶ sts.windesheim.nl + Microsoft (login, 2FA)
                           │                  ├────▶ ans.app
                           │                  ├────▶ leren.windesheim.nl (Brightspace)
                           │                  └────▶ mijn.windesheim.nl
                           │
                           └── session file, encrypted, shared by every client and the CLI
```

Every client starts its own `windesheim-mcp serve`. They share one encrypted session on disk,
behind a file lock, so logging in once is enough for all of them. Sessions are renewed without
2FA whenever the sites allow it; only when that fails does a tool say a login is needed.

**Ans allows one session per student.** When the server logs in to Ans, also silently, the Ans
tab in your browser is logged out, and the other way around. The tool's answer says when that
happened.

## Install (users)

### Claude Desktop

1. From the [Releases](../../releases) page, download the bundle for your system:
   `windesheim-mcp-darwin.mcpb` (macOS, Intel and Apple Silicon) or
   `windesheim-mcp-win32-x86_64.mcpb` (Windows).
2. Open it (double-click, or Settings → Extensions → Install extension).
3. Fill in your student number (`s1234567`) and your password. Claude Desktop stores them and
   passes them only to this server.

That is all; the bundle contains the program. Ask "log me in to Windesheim" in a chat to start.

### Everything else: install the program

macOS and Linux:

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/SilkePilon/windesheim-mcp/releases/download/v2.0.0-alpha.1/windesheim-mcp-installer.sh | sh
```

Windows (PowerShell):

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/SilkePilon/windesheim-mcp/releases/download/v2.0.0-alpha.1/windesheim-mcp-installer.ps1 | iex"
```

Use the newest version from the [Releases](../../releases) page in the URL. The installer puts
`windesheim-mcp` in `~/.local/bin` (Windows: `%USERPROFILE%\.local\bin`) and adds it to your
`PATH`. You can also download the archive for your platform from the release and put the
binary anywhere you like.

Then store your account and log in once:

```sh
windesheim-mcp setup     # student number + password (the password goes to the OS keychain)
windesheim-mcp login     # shows the number to enter in Microsoft Authenticator
windesheim-mcp status    # which sources have a working session
```

### Then add it to your client

Every client runs the same command: `windesheim-mcp serve`.

**Claude Code**

```sh
claude mcp add windesheim --scope user -- windesheim-mcp serve
```

**T3 Code, Cursor, Claude Desktop without the bundle, and other clients with an `mcpServers` config**
(Cursor: `~/.cursor/mcp.json`)

```json
{
  "mcpServers": {
    "windesheim": {
      "command": "windesheim-mcp",
      "args": ["serve"]
    }
  }
}
```

**OpenCode** (`opencode.json`)

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "windesheim": {
      "type": "local",
      "command": ["windesheim-mcp", "serve"]
    }
  }
}
```

Desktop apps do not always see your shell's `PATH`. If the server does not start, use the full
path to the binary as `command` (`which windesheim-mcp` shows it).

## Using it

Just ask. "What are my deadlines this week?", "What feedback did I get on DP14? Show me the
rubric.", "Download the assignment PDF for DP18 from Brightspace.", "What's new since Monday?"

### Logging in

When a tool needs a login, the agent calls `login`. You get a two-digit **number** in the chat
and as a desktop notification: type it in Microsoft Authenticator and approve. The agent then
calls `login_wait` until the login is done. If your account uses a code instead, the client shows
a code form, or the agent asks you for the code and passes it on with `login_code`.

The agent never needs your password; `setup` (or the Claude Desktop bundle) stores it.

After several ignored or failed 2FA requests, Microsoft blocks new ones for a while. Wait a
quarter of an hour and try again.

### Tools

| Source | Tool | What it does |
| ------ | ---- | ------------ |
| Session | `login`, `login_wait`, `login_code` | Log in with 2FA (number, approval, phone call or code) |
| | `status` | Per source, whether the session works, renews without 2FA, or needs a login |
| | `logout` | Remove the stored session (and, if asked, the password) |
| Ans | `ans_courses` | Your Ans courses of one school year |
| | `ans_assignments` | Assignments with dates and phase (upcoming, open, closed) |
| | `ans_result` | One assignment: state, your files, points per criterion, chosen rubric level, every level's description, teacher comments |
| | `ans_download` | Save a file from Ans |
| | `ans_upload` | Upload a file to an open assignment (not submitted yet). **Confirmed** |
| | `ans_submit` | Submit an assignment definitively. **Confirmed** |
| Brightspace | `bs_courses` | Your courses |
| | `bs_content` | A course's modules, files and links |
| | `bs_assignments` | Dropbox folders with instructions, due dates, your submissions and feedback |
| | `bs_grades` | Your released grades |
| | `bs_announcements` | Course announcements with attachments |
| | `bs_calendar` | Calendar events between two dates |
| | `bs_download` | Save a file from content, a folder or an announcement |
| | `bs_submit` | Hand a file in to a dropbox folder. **Confirmed** |
| mijn.windesheim | `schedule` | Your timetable with rooms and teachers |
| | `study_progress` | ECTS achieved and to achieve, also for the propaedeutic phase |
| | `official_results` | Official results (Osiris): course results with ECTS and test results |
| | `mijn_news` | News, announcements and personal messages |
| Across sources | `deadlines` | Every deadline from Ans and Brightspace, merged |
| | `whats_new` | What is new since you last asked: results, assignments, announcements, messages |
| | `search` | Search titles and file names of course content, folders, assignments and news |

Two prompts come with it: `weekplanning` (plan your week from timetable, deadlines and news) and
`feedback_samenvatting` (summarise your feedback with points to improve).

The cross-source tools say per source whether it could be read; one site being down does not
hide the others.

### Writing: always confirmed

`ans_upload`, `ans_submit` and `bs_submit` change things on the real sites, so they only run
after you confirm. In clients that can show forms, you get a summary of what will happen and a
confirm button. In other clients the agent shows you the summary, and a **confirmation code**
appears as a desktop notification on your screen; you give that code to the agent only if you
agree. When no notification can be shown (a headless machine), the write is refused.

A Brightspace submission cannot be withdrawn, and an Ans submit cannot be undone. Group-folder
submissions on Brightspace are not supported yet.

### From the command line

Every read tool is also a command, with `--json` for the same JSON the agent sees. Handy for
scripts.

```sh
windesheim-mcp deadlines --from 2026-12-07 --to 2026-12-20
windesheim-mcp whats-new                       # moves the "last seen" markers
windesheim-mcp whats-new --since 2026-11-01 --json
windesheim-mcp search "ip plan" --source brightspace

windesheim-mcp ans assignments --status open
windesheim-mcp ans result 1947974 --json
windesheim-mcp ans download 30000001 --dir ~/Downloads

windesheim-mcp bs content 202642 --path "Casusinformatie"
windesheim-mcp bs announcements --since 2026-11-01
windesheim-mcp bs download topic/202642/1698579 --dir ~/Downloads

windesheim-mcp mijn schedule --from 2026-12-07 --to 2026-12-13
windesheim-mcp mijn results --json
```

Uploading and submitting have no command: they need the confirmation step of the MCP server.

| Command | |
| ------- | - |
| `setup` | Store your student number and password |
| `login` | Log in now (2FA) |
| `status` | Which sources have a working session (`--json`) |
| `doctor` | Check keychain, session and every source; prints the config and state dirs |
| `logout` | Remove the session; `--forget-password` also removes the password |
| `serve` | Run the MCP server (what clients start) |

## Privacy

The server talks only to Windesheim's login (`sts.windesheim.nl`, Microsoft and SURFconext), to
`ans.app` (and the file storage Ans hands downloads off to), `leren.windesheim.nl` and
`mijn.windesheim.nl` with its API. Nothing else: no telemetry, no server of mine in between.
What your AI client does with the answers is between you and your client.

What is stored, and where:

| What | Where |
| ---- | ----- |
| Student number | `config.json` in the config dir (or `WINDESHEIM_ACCOUNT`) |
| Password | The OS keychain (macOS Keychain, Windows Credential Manager, Secret Service on Linux), service `windesheim-mcp-v2`; or `WINDESHEIM_PASSWORD`, which is how the Claude Desktop bundle passes it |
| Session (cookies, tokens) | `session.bin` in the state dir, encrypted (XChaCha20-Poly1305), owner-only (Unix permissions). The key is in the keychain, or in `session.key` (owner-only, Unix permissions) when there is no keychain |
| Debug outlines | `debug/` in the state dir, only for login pages the server did not recognise: the page's structure without values, e-mail addresses or student numbers; the newest 20 are kept |
| Downloads | The directory the agent asks for, or `downloads/` in the state dir. Existing files are never overwritten |
| "Last seen" markers, search index | `whats_new.json` and `search-index.json` in the state dir |

| | Config dir | State dir |
| - | ---------- | --------- |
| Linux | `~/.config/windesheim-mcp` | `~/.local/state/windesheim-mcp` |
| macOS | `~/Library/Application Support/windesheim-mcp` | the same |
| Windows | `%APPDATA%\windesheim-mcp\config` | `%LOCALAPPDATA%\windesheim-mcp\data` |

`WINDESHEIM_CONFIG_DIR` and `WINDESHEIM_STATE_DIR` override them; `windesheim-mcp doctor` prints
the ones in use.

## Troubleshooting

- **"login required" again and again.** Run `windesheim-mcp status`. If Ans keeps dropping, you
  probably have Ans open in a browser: Ans allows one session per student.
- **The login stops at an unknown page.** Run `WINDESHEIM_DEBUG_LOGIN=1 windesheim-mcp login`:
  it prints one line per login step to stderr, without secrets. The error names the outline file
  it saved in `debug/`; you can attach that to an issue (look it over first).
- **"the 2FA method … cannot be used without a browser".** Set Microsoft Authenticator or an
  authenticator-app code as your default sign-in method at
  <https://mysignins.microsoft.com/security-info>.
- **No keychain** (a server, a minimal Linux install). Set `WINDESHEIM_PASSWORD` in the client's
  config for this server; the session key then goes to `session.key`.
- **"the session is busy".** Another client is in the middle of a request or a file transfer.
  Try again in a moment. "A login is in progress" means one is waiting for your 2FA.
- **macOS asks for Keychain access after an update.** A new binary is a different program to the
  Keychain, so macOS may ask once whether it may read the `windesheim-mcp-v2` entries. Choose
  "Always Allow".
- `windesheim-mcp doctor` checks everything at once.

## Uninstall

1. Remove the server from your client (`claude mcp remove windesheim`, or delete its entry from
   the JSON config; Claude Desktop: Settings → Extensions).
2. `windesheim-mcp logout --forget-password` removes the session and the password.
3. Delete the binary (`~/.local/bin/windesheim-mcp`) and the config and state dirs listed above.
4. Optionally remove the `windesheim-mcp-v2` / `session-key` entry from your keychain.

## Build from source (developers)

Rust 1.89 or newer.

```sh
git clone https://github.com/SilkePilon/windesheim-mcp.git
cd windesheim-mcp
cargo build --release            # target/release/windesheim-mcp
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

The tests never touch your keychain or the real sites: the sites are mock servers and the pages
are anonymised fixtures. Read-only live tests exist per crate behind `--features live` and need a
prior `windesheim-mcp login`, for example
`cargo test -p wh-ans --features live --test live -- --nocapture`. No automated test ever sends a
write request to Ans or Brightspace.

Layout: `wh-http` (HTTP client and cookies), `wh-auth` (ADFS, Microsoft and SURFconext login),
`wh-session` (encrypted session, keychain, locks), `wh-ans`, `wh-brightspace`, `wh-mijn` (one per
site), `wh-core` (deadlines, what's new, search), `wh-mcp` (the MCP server), `windesheim-mcp`
(the binary and CLI).

The design and the plan per phase are in [`docs/superpowers/`](docs/superpowers/): the
[design](docs/superpowers/specs/2026-12-01-windesheim-mcp-v2-design.md) explains what each site
does and why the code is the way it is.

### Releases

Pushing a version tag (`v2.0.0`) runs [`release.yml`](.github/workflows/release.yml), generated by
[dist](https://github.com/axodotdev/cargo-dist) from `dist-workspace.toml`: it builds the
binaries and installers and creates the GitHub Release. Then
[`mcpb.yml`](.github/workflows/mcpb.yml) packs the `.mcpb` bundles (`mcpb/pack.sh`), uploads them
with their sha256, and publishes `server.json` to the MCP Registry as
`io.github.SilkePilon/windesheim-mcp`. After changing `dist-workspace.toml`, run `dist generate`;
`dist plan` checks that config and workflow agree.

## License

MIT.
