# 03 — Architecture

## Overview

```
┌──────────────────────────── Tauri app ─────────────────────────────┐
│  Webview (React + TS)                                              │
│   sidebar · composer · xterm.js terminals · file tree · diff view  │
│        │  invoke(commands)            ▲  events / channels         │
│ ───────┼──────────────────────────────┼─────────────────────────── │
│        ▼                              │                            │
│  Rust core                                                         │
│   ├─ projects     registry, open/create                            │
│   ├─ workspaces   lifecycle, naming, worktree paths                │
│   ├─ git          GitBackend trait → git CLI                       │
│   ├─ harness      definitions, arg templating, launch plans        │
│   ├─ daemon       finds/starts yardsortd; TerminalHost client      │
│   ├─ watch        notify-based fs watcher, debounced               │
│   ├─ env          login-shell environment resolution               │
│   ├─ assist       optional Jev judgments: diffs, composer hints    │
│   ├─ activity     runs, events; six harness adapters; inbox      │
│   └─ store        SQLite (state) + settings file                   │
└──────────────────────────────┬──────────────────┬──────────────────┘
                               │ local socket     │ shells out
                               ▼                  ▼
        ┌─── yardsortd (the same binary, --yardsort-daemon) ───┐   git
        │  PTY host: sessions, I/O pump, headless VT, snapshots│
        └──────────────────────────┬───────────────────────────┘
                                   │ spawns
                                   ▼
                          claude / codex / grok / …
```

The daemon is what makes closing the window harmless: it owns the pseudo-terminals, so the app
is a client that can come and go.

Rule of thumb: **the frontend holds no truth.** All state lives in the Rust core and the store; the
UI renders it and sends intents. This keeps the door open for a headless core later (see
"session persistence" below).

## Stack choices

| Concern      | Choice                                                                                                                          | Why                                                                                                                                             |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| Shell        | **Tauri 2**                                                                                                                     | Small, Rust core, all three OSes, good updater/bundler story.                                                                                   |
| Frontend     | **React + TypeScript + Vite**, Tailwind, Zustand                                                                                | Boring and well-trodden; biggest component ecosystem for trees, panels, diff views.                                                             |
| JS tooling   | **bun**                                                                                                                         | Already installed; fast. Plain `package.json`, so npm/pnpm still work for contributors.                                                         |
| Terminal     | **xterm.js** + fit, webgl (with DOM-renderer fallback; the canvas addon was dropped in xterm.js 6), web-links, unicode11 addons | The standard; what VS Code uses.                                                                                                                |
| PTY          | **`portable-pty`** (wezterm)                                                                                                    | One API over Unix PTYs and Windows ConPTY.                                                                                                      |
| App ↔ daemon | **`interprocess`** local sockets                                                                                                | One blocking API over Unix domain sockets and Windows named pipes; no async runtime needed for a handful of connections.                        |
| Git          | **`git` CLI** behind a `GitBackend` trait                                                                                       | Worktree support in libgit2/gitoxide is partial; the CLI is the reference implementation and respects the user's config, hooks and credentials. |
| State        | **SQLite** via `rusqlite` (bundled)                                                                                             | Projects/workspaces/sessions are relational; bundled build avoids system-lib differences.                                                       |
| Settings     | TOML file in the OS config dir                                                                                                  | Human-editable, easy to back up and diff. Harness definitions live here.                                                                        |
| Paths        | `directories` crate                                                                                                             | Correct config/data dirs per OS.                                                                                                                |
| FS watching  | `notify` + debouncer                                                                                                            | Cross-platform; honour `.gitignore` via the `ignore` crate.                                                                                     |
| Diff view    | CodeMirror 6 merge view _(tentative)_                                                                                           | Much lighter than Monaco. See open questions.                                                                                                   |
| Assist       | TypeSafe **Jev** over HTTP (`reqwest`, the updater's TLS stack); key in the OS credential store (`keyring`)                     | A judgment model answers typed questions, so there is no generated text to parse. The key must never reach `settings.toml`.                     |

## PTY & terminal data path

How it works: the Rust core opens a pseudo-terminal and spawns the harness attached to it, so the
harness believes it is in an ordinary terminal. xterm.js in the webview is the terminal _emulator_:
it parses the escape sequences, keeps the screen grid and draws it. This is the same split VS Code
and every Electron terminal use (xterm.js + `node-pty`); we swap `node-pty` for `portable-pty` and
Chromium for the system webview.

- One session per terminal tab, serviced by three threads: a **reader** blocking on the PTY, a
  **waiter** blocking on the child, and a **pump** that batches output, feeds the **headless
  terminal state** (see below) and fans out to viewers.
- **Output**: reader thread → Tauri `Channel` carrying raw bytes → `xterm.write()`. Use channels,
  not global events: they are ordered, per-session and avoid JSON-encoding the stream. Coalesce
  reads into ~16 ms batches so a TUI that repaints constantly doesn't flood IPC.
- **Input**: `xterm.onData` → `write(session_id, bytes)`. IPC calls are dispatched to a thread
  pool, so back-to-back calls can run out of order; the frontend therefore sends one write at a
  time and coalesces whatever is typed meanwhile into the next (`writer.ts`).
- **Resize**: fit addon → `resize(cols, rows)`, debounced.
- **Activity signal**: the pump timestamps the last output; the sidebar status dots derive from
  that plus process liveness. We never parse harness output for meaning.
- **Exit**: capture exit code, keep scrollback, surface Resume/Fork actions. `Exited` is announced
  only after all output has been delivered. Where end-of-file never arrives (ConPTY; a background
  grandchild holding the terminal) the pump stops once the PTY has been quiet for 150 ms.

### Rendering & performance expectations

Agent workloads are low-throughput (KB/s); the cost is full-screen repaints while a harness streams.

| Webview            | Expectation                                                                                       |
| ------------------ | ------------------------------------------------------------------------------------------------- |
| WebView2 (Windows) | Chromium — on par with Electron.                                                                  |
| WKWebView (macOS)  | Fast JS and WebGL — no concern.                                                                   |
| WebKitGTK (Linux)  | **The risk.** WebGL is less reliable; NVIDIA + Wayland has known DMABUF blank/slow-window issues. |

Renderer policy: try `@xterm/addon-webgl`; on context loss or init failure fall back to xterm's
built-in DOM renderer (the canvas addon is not available for xterm.js 6). Expose a setting to force
either. Linux mitigations to evaluate in M1: `WEBKIT_DISABLE_DMABUF_RENDERER=1`, preferring the
integrated GPU on hybrid laptops. The planning machine (RTX 3070 Ti + Radeon 680M, WebKitGTK 2.52,
Hyprland) is exactly the hard case, so M1 is a meaningful test.

### The PTY host boundary (daemon-ready)

Reference apps in this space run a **terminal daemon**: a background process owns the PTYs and the
window is just a client, tmux-style. That is not about rendering speed — it is what lets agents keep
working when the window closes, crashes or updates. The `pty` module was written as a **PTY host**
with a message-shaped API from day one, so that the move could be made without anything above it
changing:

```
spawn(LaunchPlan) -> SessionId          list() -> [SessionInfo]
attach(SessionId) -> Snapshot + stream  detach(SessionId)
write(SessionId, bytes)                 resize(SessionId, cols, rows)
kill(SessionId, signal)                 events: output, exit, activity
```

- **v1:** the host ran in-process; "transport" was a function call plus a Tauri channel.
- **Since M9:** the same host runs in a separate process, the transport is a local socket, and the
  app is one client of it. Nothing above the boundary changed — `terminal.rs` and `sessions.rs`
  hold an `Arc<dyn TerminalHost>` and cannot tell which they have.
- Rules that made this cheap, and still hold: the host depends on nothing from Tauri or the UI;
  every request and event is a serialisable type; sessions are addressed by id, never by handle;
  the host — not the frontend — is the owner of scrollback and terminal state.

**Headless terminal state.** To restore a screen on (re)attach, raw byte replay is not enough for
alt-screen TUIs. The host feeds output through a headless VT parser in Rust (`vt100`, 10 000 lines
of history) and can emit a **snapshot** — a byte sequence that repaints the
current screen — followed by the live stream. This pays off immediately in v1 (clean switching
between workspaces without keeping every xterm instance mounted) and is mandatory for the daemon.

A snapshot can be cut between any two bytes, even inside an escape sequence or a character,
because batches end wherever a read ended. `snapshot::Headless` makes that safe: it follows the
parser's state machine (`unfinished.rs`) and ends every snapshot with the open sequence's raw
bytes, so the next batch completes it in the viewer. A control such as LF or BS inside a
sequence is carried out at once and the sequence goes on; the snapshot already shows its effect,
so it is not among those bytes. It also gives the parser a split character
whole, with the next batch, because `vt100` 0.16 drops the byte after a character split across
two `process` calls. Viewers' own streams are never held back.

`PtyHost::attach_numbered` is the same attach with positions: the snapshot says which item of
the session's output it holds, and each later batch, and each resize, carries the next number.
It is what a remote viewer needs to prove it lost and doubled nothing, and the daemon carries it
since its protocol 2 ([27 §8](27-remote-r2.md#8--what-the-fifth-slice-adds)). A numbered viewer
is also told who controls the session, and when that changes or a hold lapses, and when the
program ends. From the first numbered viewer on, a session keeps the last 256 KiB of the stream,
so a viewer that lost its connection resumes after the last item it drew
(`PtyHost::resume_numbered`) instead of being sent the screen again; past that, it gets a
snapshot. The daemon carries both since its protocol 3
([27 §10](27-remote-r2.md#10--what-the-seventh-slice-adds)).

**One terminal answers.** Programs can query the terminal and wait for an answer — above all
"where is the cursor?" (`ESC [ 6 n`), but also what the terminal is, its colours and its modes.
Only one viewer, the _responder_, is shown those questions: the terminal attached most recently.
Every other viewer, numbered ones included, gets the output with them taken out
(`pty_host::queries`), so the app and `ys attach` open on one terminal answer once. With no
terminal attached, or while a lease holder controls the terminal, the host answers the cursor
question from its headless terminal. The choice is made under the same lock that delivers
output, so exactly one reply is ever sent. This is load-bearing on Windows: `portable-pty`
creates the pseudo-console with `PSEUDOCONSOLE_INHERIT_CURSOR`, which makes ConPTY ask that
question at startup and run nothing until it is answered.

**One controller.** Typing or pasting from this computer gives it control of the terminal at
once. Anyone else — a device through the relay — asks for a lease, renews it, and numbers its
input under it; typing here ends the lease (`pty_host::control`). A terminal saying where the
pointer and focus are is not typing, and takes nothing. A lease holder's size stands while it
holds control, and the size asked for here comes back after. What the app types on its
own, a workflow's message, takes no control and waits while a lease is held
(`type_unattended`).

- **Re-attach**: switching workspaces detaches the view; the session keeps running in the host.
  On re-mount: `attach` → write snapshot → stream live.
- **App quit**: merely a disconnect. The conversation is still running when the app comes back,
  and its record is left `running` rather than settled as _interrupted_. Resume args are still
  what brings back a conversation whose **process** is gone — see [04-harnesses](04-harnesses.md).

### The daemon (`yardsortd`)

The daemon is **the app's own executable, re-run with `--yardsort-daemon <socket>`** — the same
trick `--yardsort-print-env` uses. No second binary means nothing extra to bundle, sign or
notarize on three platforms, and the daemon can never be a different build from the app that
started it. The flag is handled in `main` before Tauri is touched, so a daemon never creates a
window or a webview.

`ys` and `yardsort-host` (a computer with no screen, [35](35-remote-r4-r5.md)) handle the same flag
first thing, so whichever starts a profile's daemon, the daemon is that program's own build.

| Concern                   | Decision                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| ------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Transport                 | `interprocess` local sockets: a **socket file** on Unix, a **named pipe** on Windows.                                                                                                                                                                                                                                                                                                                                                                            |
| Who may connect           | The socket file is `0600` — Linux checks write permission on it, so that is the lock; its directory is tightened to `0700` too where we own it, which the last fallback (`/tmp`) is not. A named pipe's default descriptor is already limited to the user's session. Linux abstract sockets are deliberately _not_ used: they have no filesystem permissions, and anything that can connect can type into an agent.                                              |
| How many                  | **One per data directory**, addressed by an FNV-1a tag of its path. `YARDSORT_DATA_DIR` therefore isolates a throwaway profile's agents as well as its database.                                                                                                                                                                                                                                                                                                 |
| Who starts it             | Whichever app finds nobody listening, under a lock file so two starting at once produce one daemon. A socket left by a killed daemon is cleared first.                                                                                                                                                                                                                                                                                                           |
| Who stops it              | `Shutdown` from the app (the quit dialog's "Stop them"), or itself once no client is connected **and** no session is running, after a 10 s grace so a restarting app does not take it down.                                                                                                                                                                                                                                                                      |
| Upgrades                  | A protocol number, separate from the app version. Same number → just talk. Older, and the daemon is idle → replace it silently. Older, with agents running, and only added to since (1 → 2 → 3) → keep using it; what came later waits until it is replaced. Anything else with agents running → leave it alone, run terminals in-process, and tell the user. Killing work nobody agreed to lose is never the answer.                                            |
| Wire format               | `[u32 len][u8 kind][payload]`. Requests, responses and events are JSON, reusing the host types' `serde` impls; **output has a frame kind of its own and stays raw bytes**, so a repainting TUI never pays for JSON. Numbered output (protocol 2) has another, with the item's number in front; protocol 3 adds a resume, who controls the session and its exit to it, sent only to clients of 3.                                                                 |
| Back-pressure             | Each connection has a writer thread and a queue; a client that stops reading is dropped at 32 MiB rather than allowed to block the session's pump thread. Dropping it is safe — reattaching starts from a snapshot.                                                                                                                                                                                                                                              |
| Logs                      | The app hands the child `daemon.log` in the data directory, replaced on each start. Started by hand, it keeps its terminal.                                                                                                                                                                                                                                                                                                                                      |
| Exit spool                | A third argument, `<data-dir>/activity/spool`, where the daemon keeps one JSON file per `Exited` (atomic rename, capped at 2 000, drops counted) for clients that were not connected to hear it. Whichever client connects next drains it into SQLite. No protocol change; a daemon without the argument simply never spools.                                                                                                                                    |
| Its share of the computer | Every program in a terminal starts at a lower priority (`pty-host`'s `priority.rs`; what it starts inherits that). On Linux the daemon has a systemd scope of its own (`own_scope.rs`), with a `CPUWeight` below other applications' and the memory ceiling from `[terminals]` in the settings. Whoever connects sets both, so a daemon that was already running takes them too. A ceiling below what its programs hold is never set: it would end some of them. |

`attach` needed one adjustment to cross a socket. In-process, the snapshot is handed to the sink
_before_ `attach` returns, under the lock that delivers output, so no byte is lost or doubled.
Over a socket the response would race those bytes — so the **client** picks the stream id and
registers its sink before sending the request. The daemon's own attach stays atomic and tags that
session's output with the id the client chose.

Prompt delivery over `stdin` moved into the host for the same reason: it waits for the program to
settle, which can take seconds, and it must still land if the window closes meanwhile. It rides
along in the `LaunchPlan`.

## Environment resolution (important)

GUI apps do not inherit the user's interactive shell environment. On macOS, and on Linux when
launched from a desktop launcher, `PATH` will be missing mise/asdf/nvm/cargo/homebrew entries — so
`claude` or `codex` simply won't be found even though they work in the user's terminal. (On the
machine this was planned on, every harness is installed via mise.)

- **Unix**: at startup run the user's login shell once — `$SHELL -i -l -c '<yardsort>
--yardsort-print-env'` — with a timeout. Asking our own binary to dump the environment (between
  markers, NUL-separated) avoids depending on `env -0` or any shell's syntax, and ignores whatever
  the startup files print. The result is cached and is the _whole_ environment of every spawn;
  `env_info(reload: true)` re-runs it.
- **Windows**: use the process environment; re-read user/system `PATH` from the registry on reload.
- Resolve the harness `command` against that `PATH` ourselves so "not found" becomes a clear,
  actionable error in the UI (with the PATH we searched), not a silent dead terminal.
- A workspace launch is given `YARDSORT_RUN_ID`, `YARDSORT_WORKSPACE_ID` and, for a harness,
  `YARDSORT_SESSION_RECORD_ID` — ids only, appended to the resolved environment (see
  [activity](#activity-runs-and-lifecycle-events)). Project setup scripts get `YARDSORT_PROJECT`
  and `YARDSORT_WORKSPACE` as paths. Nothing else is added: `TERM` and friends are whatever the
  user's shell had.

Harnesses are spawned **directly with an argv array — never through a shell string.** This removes
a whole class of quoting bugs, especially for prompts and especially on Windows.

## Git & worktrees

Operations needed for v1, all via the CLI with `--porcelain` / `-z` output where available:

| Need                | Command                                                                                             |
| ------------------- | --------------------------------------------------------------------------------------------------- |
| Is repo / find root | `git rev-parse --show-toplevel`                                                                     |
| Default branch      | `git symbolic-ref --short refs/remotes/origin/HEAD`, else current branch, else `init.defaultBranch` |
| Create workspace    | `git worktree add -b <branch> <path> <base>`                                                        |
| List / reconcile    | `git worktree list --porcelain`                                                                     |
| Remove workspace    | `git worktree remove [--force] <path>` (+ optional `git branch -D`)                                 |
| Changes             | `git status --porcelain=v2 -z`, `git diff --name-status -z <merge-base>`                            |
| Diff content        | `git diff <merge-base> -- <file>`, `git show <rev>:<file>`                                          |
| Commit              | `git add --all` then `git commit --message <message>`                                               |
| Push                | `git push --set-upstream <remote> <branch>`, never forced                                           |
| Where it stands     | `git rev-parse --abbrev-ref @{u}`, `git rev-list --left-right --count <ref>...HEAD`, `git var`      |

Decisions:

- **Worktree location**: outside the repo, under a Yardsort-owned root —
  `<data-dir>/worktrees/<project-slug>/<workspace-slug>`; configurable. Keeping it outside avoids
  polluting the repo and confusing tools that walk the tree. Keep the path **short** — Windows'
  260-char limit bites deep `node_modules` trees (also recommend `core.longpaths=true` there).
- **Branch naming**: `<prefix>/<workspace-slug>`, prefix default `ys`, configurable. Local
  extraction prefers an explicit task clause anywhere in the first message, skipping fenced code
  and recognized request lead-ins. It falls back to the opening prose, removes filler words and
  caps the slug at four words / 32 ASCII characters. This is a heuristic, not a model summary;
  existing workspaces are not renamed automatically.
- **Reconciliation**: on startup and on focus, compare the DB with `git worktree list`. Worktrees
  git has that the DB does not are adopted only when they sit under Yardsort's worktree root —
  ours, lost when a project was removed and re-added; any other worktree is the user's business
  until they import it, and a forgotten one is hidden (its row and sessions kept) rather than
  deleted, so importing it again finds its history. A removed project is hidden the same way,
  and opening its folder again revives it with every workspace and session, unless the user
  chose to delete the record. Worktrees
  deleted behind our back are marked _missing_, not silently dropped. A worktree whose _branch_
  was deleted too has nothing to restore from: it is marked _gone_, and Yardsort asks once whether
  to forget the workspace. Only the vanished case asks git about branches, so the usual listing
  costs no extra process.
- **Deleting** a workspace with uncommitted or unmerged work requires explicit confirmation that
  names what will be lost.
- Project automation lives in SQLite's `project_automation` table (JSON configuration keyed by
  project id), shared by the app and CLI. After recording a new/restored worktree, the core copies
  explicitly configured regular files without overwriting, then runs a noninteractive executable
  plus argv in the resolved environment. Failures retain the row, branch and files. Setup output
  goes to an exclusive log in the private Git directory outside the checkout, with a ten-minute
  process timeout. A `workspace_preparation` table records worktrees created here, including
  existing-branch opens; imports and adopted worktrees remain opted out on restore. Git removes
  logs with the worktree. Local workspaces are not prepared. The Run action launches a regular
  daemon-owned PTY, tagged with `projectRun`, and reuses a running session for that workspace.

### The forge (`crates/core/src/forge.rs`, `src-tauri/src/publish/`)

Sending a workspace's work out is two layers, because only one of them can be relied on.

The **remote URL** is always there. Parsed into host / owner / repository it yields a _compare_
page — the forge's own "open a pull request" form with both branches filled in. No account, no
token, no extra program, and the same three lines of code serve GitHub, GitLab, Bitbucket and the
Gitea family. This is the floor, and it is why there is no per-forge integration to write.

**`gh`**, when the user has it and is logged in, does the rest: opens the pull request without
leaving the app, and reports what the pull request and its checks are doing. It is found on the
user's `PATH` and spawned with an argv array, exactly as git and the harnesses are — the shared
mechanics live in `program.rs`, which `Git` and `Gh` both sit on.

**No forge credentials of our own.** `gh` already keeps the user's, somewhere they expect and can
revoke; a second copy in our credential store would be one more secret to leak. Everything
therefore degrades to the link when `gh` is missing or logged out, and that is a supported state
rather than an error to report.

**Pull requests are fetched per _project_, not per workspace.** One `gh pr list` answers for every
row, cached for 30 seconds in `publish::Forge`, and a workspace finds its own by head branch.
A workspace can own several: `forge::pull_requests_from` also counts PRs whose branch the
worktree checked out before they were opened, and PRs whose head is a commit made in it, both read
from the worktree's own `HEAD` reflog (`git::head_history`). The project answer carries each
workspace's numbers; the window shows the head branch's PR first and the rest beside it. The map
costs a few `git` processes per workspace, so `Forge::owned` reuses it for as long as the PR list
it came from is fresh and unchanged. The
obvious shape — ask about this branch — costs one network round trip per workspace every time the
window regains focus. The response includes base branch, head OID, review decision, line counts,
update time and individual checks for the shared sidebar/toolbar preview. Matching a reused branch
prefers an open PR, then the highest PR number, independently of response order. Request generations
keep a slower earlier fetch from overwriting a later one in the core cache and frontend project
store; invalidation also fences out fetches started before a push or merge.

**Two tiers, one list.** That `gh pr list` — the newest fifty of any state, every check by name
— is the _recent_ tier. The Pull requests view needs every open pull request, and `gh pr list`
cannot give 200 of those with their checks from a busy repository: GitHub answers 502 or 504
after ten seconds ([22 § what was measured](22-pull-requests.md#what-was-measured)). So the
_open_ tier is a query of our own through `gh api graphql` (`Gh::open_pull_requests`): fifty to
the page, a cursor between pages, a time limit on each, and the checks _counted_ by state rather
than listed. `{owner}` and `{repo}` are `gh`'s placeholders, so it is the repository `gh pr
list` picked in the same folder. A page that fails keeps the pages before it and says why.
`publish::Forge` holds both tiers and `compose` makes one list of them: a pull request both have
is the recent tier's, and the open tier adds the older open ones. The open tier is read once at
start and then only while the view is showing (`project_pull_requests(…, full)`); an
invalidation keeps its rows and marks them out of date rather than dropping them, because
nothing would read them again until the view opened. `CheckCounts` is the one place a check's
state is classified, and `Checks` is worked out from it, so a badge and a row cannot disagree.

**Pull requests in other repositories** cannot be found that way: one an agent opened in a nested
clone inside a parent project's checkout has no branch or commit in any workspace. So they are
written down — `tracked_pull_requests` (migration 0023), one row per workspace and link, by
`ys pr track`, **Track pull request…**, or (from slice 2) an adapter that saw one created — and
the rules for a link and for refusing the project's own repository are in the core
(`yardsort_core::tracked`), shared by the app and `ys`. `publish::tracked` reads each one with
`gh pr view <url>`, which needs no repository around it: four at a time, at most twenty per
project, an open one again with the project's list and a merged or closed one every ten minutes,
kept by link in `Forge`. They reach the window as `ProjectPullRequests::tracked`, and the window
keys them by repository and number, never by number alone. A trigger whose workflow is about one
elsewhere watches each tracked one by repository and number, in `tracked_pr_watches` (migration 0028) beside the workspaces' own `pr_watches`. See [38](38-pull-requests-elsewhere.md).

**Tasks** are a project's GitHub issues, and the same idea one step further out: the reading and
the rules are in the core (`yardsort_core::tasks`) so that the app and `ys task` share them, and
what the app adds is a cache. `TaskSource` is the seam a second source goes behind; `GitHub` is
the one implementation, two queries of our own through `gh api graphql` — a page of issues with
the last five comments' authors, and one issue with its conversation. Whether a task **needs an
answer** is decided there, once, from who spoke last (`tasks::needs_answer`), and `Filter` is
what `ys task list` narrows by. `publish::tasks::TaskCache` keeps each project's open tasks and,
separately, its closed ones for 30 s, each with a request counter so an older answer never
replaces a newer one; a reading that got nothing keeps what was known and says why. Tasks are
read once per project at start and then only while the Tasks view is showing
(`project_tasks(…, closed)`). `ys` has no cache: it asks `gh` when it is run.

**Delegating a task** is `tasks::delegate`: the first message, written in the core so the
composer and `ys task start` send the same one, and `TaskRef`, what a workspace keeps of the
task it was started from. The message quotes the issue between two lines carrying a mark made for that
one message, which nobody who wrote the issue could have known — issue text is a stranger's,
and it is about to be read by an agent with a shell. The window passes the `TaskRef` back when
it asks for the workspace, and the core records it only if it is one it handed out for that
project (`TaskCache::issued`). The link is a row in `workspace_tasks` (migration 0014), written
only when a workspace is created from a task and gone with the workspace; `Workspace.tasks`
carries it to the window, which matches tasks to workspaces by URL. Delegating writes nothing to the forge.

**Managing tasks** does: `TaskSource` has `create`, `comment`, `close`, `reopen` and `edit`,
each one `gh issue …` with any words on standard input, and the app's commands run them through
`publish::tasks::writing`, which marks the project's cache out of date whatever came of it. The
core confirms nothing; the window asks before closing and reopening, and `ys` wants `--yes` for
the same two. A link is looked up before anything is written through it, so another
repository's issue is never the one changed. See [23-tasks](23-tasks.md).

**Acting on any pull request of a project** is `publish::pull_requests`: merge, close, reopen.
Each asks the forge about that one pull request again first (`gh pr view`), and refuses if it
is no longer what the confirmation showed. Unlike the toolbar's commands these do not require
that a workspace owns it — that is the point of the view — and the confirmation says whose it
is instead.

**One pull request in full** (`Gh::pull_request_summary`, `Forge::summary`) is `gh pr view` for
the list's fields plus the description, the comments and the reviews, kept for 30 seconds by
project and number. It is what the view's Summary shows, and it is read when a row is opened and
again when the list says the row changed. Descriptions and comments are other people's text:
the window renders them as Markdown with raw HTML dropped, no image loaded, and links handed to
the opener, and a comment the forge has hidden loses its words in the core.

**A pull request's diff** needs its commits and no checkout. `fetch_for_diff` fetches
`refs/pull/<n>/head` into `refs/yardsort/pull/<n>/head`, and with it the base commit the forge
recorded, by id; it is pinned under `…/base`. Those refs are Yardsort's own namespace: no branch
or remote-tracking ref moves, and they are deleted when a pull request leaves a list that is
whole (`prune_refs`). The diff is `changes::Between` over the head and its merge base with that
base — the same `FileChange` and `FileDiff` a workspace's changes are, which is why the same
viewer shows both. Measuring from the recorded base rather than the base branch's tip is what
keeps a merged pull request's diff from coming out empty.

**Writing to the forge** is three `gh` calls with the user's words on standard input, never in
an argument: `gh pr comment --body-file -`, and `gh api -X POST …/pulls/<n>/comments` with
`-F body=@-` for a comment on lines. Comments on lines are read with `gh api --paginate --slurp`,
which `gh pr view` does not return. **A note on lines for an agent** reuses the conflict
helper's two halves — `plan` chooses the conversation, `deliver` reaches it, never a busy one —
with words from `code_note::prompt`; with no workspace, `prepare_branch` and the composer, the
note as its first message. The window shows each comment thread under its lines as a block
widget in CodeMirror, mapping a comment on the old text to the new text through the merge
view's chunks.

**A pull request's branch, for a workspace** (`prepare_branch`): a branch already here is never
moved; one in the project's remote is fetched into its remote-tracking ref and a local branch
made to track it; one from a fork becomes `pr/<n>` at `refs/pull/<n>/head`, with that ref
recorded as the branch's upstream (`Git::follow_pull_request`, what `gh pr checkout` does). The
upstream is how the workspace is tied to its pull request — `publish::state` and
`pull_requests_of` read it back with `Git::followed_pull_request`, not the branch's name — and
it is why `git pull` follows the pull request while a plain `git push` refuses. Yardsort's own
push refuses such a branch in the core. The remote fetched from is the one whose URL names the
pull request's repository, which in a clone of a fork is `upstream`, not `origin`. A branch name
that came from the forge is checked with `git check-ref-format` before any command sees it.

Merging is a separate workspace command. After the user confirms a method, number and head, the
core asks the forge again, checks the PR is still open, still one of the workspace's and still at
that head, and calls `gh pr merge` with an argv array and `--match-head-commit`. It never requests
branch deletion or administrator bypass. GitHub remains responsible for permissions, branch
protections and merge queues. The project cache is invalidated even if the command fails, and the
toolbar refreshes the PR list.

Resolving merge conflicts is handed to an agent, never done by the core. `gh` reports `mergeable`
with the rest of the list; when it says `CONFLICTING`, the toolbar offers to ask the agent that
opened the PR. `conflicts::author` picks the conversation from the store alone — the harness run
alive when the forge says the PR was opened, else the conversation given the task, else the newest
— and nothing it printed is read. Both commands refuse a PR the workspace does not own
(`publish::ensure_own`), as merging does. `workspace_conflict_helper` names the conversation for
the confirmation and returns its record id; `workspace_resolve_conflicts` takes that id back,
asks `gh pr view` again, refuses if the choice has moved to another conversation, then types the
request into the running
session if it is quiet (never if busy), resumes the conversation with the request as a
`PendingPrompt` the host types once it is ready, or starts a new conversation of the same harness
as a handoff, so the record's task stays the user's words.

## Data model (SQLite)

`yardsort.db` in the OS app-data directory (override with `YARDSORT_DATA_DIR`). Migrations are
numbered SQL files in `crates/core/migrations/`, applied in order and tracked with `user_version`.

A database written by a newer build is refused rather than touched. The app then says so in a
**Yardsort cannot start** dialog and exits with status 1 when it is closed, as it does for any
other error while starting. That cannot be left to Tauri: an error from the setup hook becomes a
panic, and release builds abort on panic, so the process would die without a word. A start that
fails this way also clears the Wayland marker (`display.rs`), so it is not mistaken for a failed
Wayland start.

An upgrade cannot be undone, so before applying migrations to an existing database the store
writes `yardsort.db.before-upgrade` (`VACUUM INTO`, then a rename): something the version before
the upgrade can still open. The pending migrations then run in one transaction, so an upgrade that
stops partway leaves the schema it started from, and a retry copies that schema again, never an
in-between one the version before cannot read.

```
projects    id, name, root_path (unique), sort_order, created_at
workspaces  id, project_id → projects (cascade), kind ('local' | 'worktree'), name, path,
            branch, base_branch, status ('active' | 'archived'), sort_order, created_at
ui_state    key, value (JSON)   -- selection, collapsed projects, last-used picks
sessions    id, workspace_id → workspaces (cascade), harness_id, model, effort,
            harness_session_id, title, forked_from, state ('running' | 'ended'), exit_code,
            pty_session_id, started_at, ended_at
```

`local` is a real row (`kind = 'local'`, `path = root_path`, exactly one per project) so the rest of
the code never special-cases it. What is _checked out_ in a workspace is never stored: it is asked
of git whenever projects are listed, because branches change behind our back. A project whose
folder has vanished is flagged `missing`, not dropped — it comes back by itself if the folder does.
Removing a project only forgets it; nothing on disk is touched. Harness definitions are _not_ in
the DB; they live in the settings file.

**Session records** are what let a conversation outlive its process. One row per _harness
conversation_ (shells have nothing to come back to): which harness, and the harness's own id for
the conversation when we chose it. The PTY session carries a `record` label pointing at its row.
When the process exits the core settles the row _before_ announcing the exit; rows still `running`
at startup died with the previous run and are ended without an exit code ("interrupted").
**Resume** reuses the row with `resume_args`; **Fork** makes a new row (`forked_from`) and passes
`{new_session_id}` so the copy is resumable too. An archived workspace keeps its rows — and its
path — so restoring it puts the folder back where the harness filed its conversations.

**Activity.** The PTY host reports `Busy` when output starts and `Quiet { busyMs }` once nothing
has been printed for 3 s. Agents animate a spinner while they think, so for them silence means
"waiting for you". The UI turns this into status dots, marks work that finished unwatched, and
sends a desktop notification for bursts of 8 s or more — never for shells, and never while you
are looking at the terminal. Nothing is ever parsed out of the output.

Live sessions themselves are not in the database — the PTY host owns them. Each carries a `workspace`
label, which is how terminal tabs find their workspace after a webview reload.

### Activity: runs and lifecycle events

Migration 0009 adds what [09-agent-events-and-memory](09-agent-events-and-memory.md) calls stage 1,
as decided in [10-agent-events-stage-1](10-agent-events-stage-1.md):

```
agent_runs               id, workspace_id → workspaces (cascade), session_id → sessions (set null),
                         kind ('harness' | 'shell' | 'program'), harness_id, harness_session_id,
                         pty_session_id (unique), launched_by ('app' | 'cli'), started_at,
                         ended_at, exit_code, end_reason ('exited' | 'interrupted' | 'spawn_failed'),
                         collection ('lifecycle')
agent_events             seq (autoincrement), id, schema_version, workspace_id → workspaces (cascade),
                         session_id → sessions (set null), run_id → agent_runs (cascade),
                         occurred_at, received_at, kind, producer, method, fidelity, source_key,
                         privacy_class, payload (JSON); unique (producer, source_key)
agent_event_diagnostics  name, count, last_at, last_detail
```

A **run** is one process in a workspace's PTY, a fourth id beside the session record, the PTY
id and the harness's own conversation id. `Launcher` writes its row _before_ spawning, attaches
the PTY id after, and links the session record once that exists — so a process that exits before
anyone hears of it still has something to be matched to. Every write goes through
`activity::Recorder`, which prints and counts a failure and never raises one: a database that
cannot take the row must not stop the harness. The unique source key makes delivery idempotent:
an exit heard live, found in the daemon's spool, settled right after a launch, or reconciled at
startup is one row, and the event says which of those it was (`via`). Payloads are metadata only
— never the prompt, the argv, a path or output. The timeline (Settings → General, experimental)
and `ys activity` read it; `ys activity export` is the one export, NDJSON.

**What an agent reports** (stage 2, Claude Code only, opt-in) arrives the same way the exit spool
does, in reverse. A recorded launch of harness `claude` is given `--settings
<data-dir>/activity/hooks/claude.json`, whose hooks run _this executable_ — the app's, `ys` or `yardsort-host`,
whichever launched — with `--yardsort-hook claude <inbox>`, as an argument list. That mode runs
before Tauri or clap: it reads the payload, keeps metadata (`activity/claude.rs`), writes one file
to `<data-dir>/activity/inbox/` (`activity/inbox.rs`, atomic rename, 10 000 cap, drops counted)
and exits 0. `activity::import_inbox` places each entry by `YARDSORT_RUN_ID` from the hook's
environment, else by the agent's session id (`Store::run_by_harness_session`), else by workspace,
never by path; the app and `yardsort-host serve` drain on start, on every exit and on a `notify` watch of the
directory (`yardsort_core::runtime`), the app then emitting `ActivityChanged`; `ys` drains with the
spool. Producer `claude`, method `hook`, fidelity
`reported`. Nothing of the user's Claude Code configuration is touched, and the daemon knows
nothing of any of it. See [11-agent-events-stage-2-claude](11-agent-events-stage-2-claude.md).

**Codex** takes the same road with a different first step. Its hooks are trust-gated, so a
recorded `codex` launch is given `-c notify=[<exe>, "--yardsort-hook", "codex", <inbox>, …]`
instead — Codex runs that at the end of every turn, as an argument list, with the turn's ids as
the last argument — and the hook leaves a _trigger_ in the inbox. The drain (`activity/codex.rs`)
reads the turn out of Codex's own session file under `CODEX_HOME/sessions/`: commands with exit
codes and durations, file changes with paths, MCP calls, token usage, turn timing; each fact
with its own source key, so a turn read twice is one row per fact. A turn the file has not
finished is retried for five minutes, then recorded from the trigger alone. Producer `codex`,
method `session_file` (or `notify`). See [12-agent-events-stage-2-codex](12-agent-events-stage-2-codex.md).

**OpenCode** is given a plugin. A recorded `opencode` launch gets `OPENCODE_CONFIG_CONTENT`
in its environment — `{"plugin":["file://<data-dir>/activity/hooks/opencode/index.js"],
"plugins":["file://<data-dir>/activity/hooks/opencode"]}`, the file for OpenCode 1 and the folder
for OpenCode 2, merged by OpenCode with the user's configuration and with whatever the variable
already held — and the plugin, written from a template in the binary before each launch
(`activity/opencode-plugin.js`, one module whose default export both versions start), runs
inside OpenCode's process: it keeps a whitelist of fields from a few hooks and bus events and
hands each to the executable in hook mode on stdin, 2's marked `api: 2`. Which version it is,
`opencode --version` says before arming; OpenCode 2 is also given `--standalone`, so its
sessions run in a server of the launch's own and not in the background service all its launches
share, whose environment is another launch's. `ResolvedLaunch::env` is how a launch carries
variables of its own. Producer `opencode`, method `plugin`. `--pure` means no plugin, and so,
for OpenCode 2, does `--server`. See
[13-agent-events-stage-2-opencode](13-agent-events-stage-2-opencode.md).

**Grok** is given nothing. Its session directory, `$GROK_HOME/sessions/<encoded cwd>/<id>/`,
holds an `events.jsonl` that is metadata by Grok's own design and a `usage.json` of tokens per
turn; Yardsort chose `<id>` at launch and recorded it on the run, so `activity/grok.rs` finds
the directory by id and reads it as it grows — from a cursor the app's inbox watcher keeps per
run, on its tick while a Grok run is going and for ten minutes after it ends; `ys` reads it whole
with the spool, the unique source keys making that harmless. Producer `grok`, method
`session_file`. See [14-agent-events-stage-2-grok](14-agent-events-stage-2-grok.md).

**OMP and Pi** share an extension API, so they share an adapter. A recorded launch of either is
given `-e <data-dir>/activity/hooks/<harness>.ts`, written from a template in the binary
(`activity/pi-extension.ts`) before each launch; the extension subscribes to notification
events only — never `tool_call`, which can block — reduces each to a whitelist of fields inside
the agent's process, and spawns the executable in hook mode with the result on stdin. Producer
`omp` or `pi`, method `extension`. `--trusted-extension` among the user's arguments means no
extension. See [15-agent-events-stage-2-pi-omp](15-agent-events-stage-2-pi-omp.md).

**Cursor** is Claude Code's pattern with a directory: a recorded `cursor` launch is given
`--plugin-dir <data-dir>/activity/hooks/cursor-plugin`, a manifest and a `hooks.json` written
before each launch whose commands are `'<exe>' --yardsort-hook cursor '<inbox>'` — a shell
string, the one place in the tree, because that is the only form Cursor takes; the two paths
are single-quoted. Passive events only. Producer `cursor`, method `hook`. Built from the
documentation and owed a recording. See [16-agent-events-stage-2-cursor](16-agent-events-stage-2-cursor.md).

### Smoke tests (`crates/core/src/smoke/`)

A smoke test is a YAML file in a repository's `.yardsort/tests`, read and checked by
`smoke::parse` the way a workflow file is: serde's pass over spanned raw structs, then every
name, key, expectation, browser action and `{{ variable }}` checked and reported with a line and
column. What the two parsers share — the problem type, serde's errors tidied, the lenient read of
a file's heading, positions in the source, durations and "did you mean" — is `yaml.rs`, and the
template language is `template.rs`, both at the crate root.

Migration 0019 adds runs: `test_runs` and `test_step_runs` as rows, `test_approvals` by content
hash, and `project_test_env`. `smoke::runs::queue` is the one door, whoever asks; a file whose
hash nobody approved is queued as `awaiting_approval`, and only the app moves it on.
`smoke::runner` is a process per run, this executable started again with a flag (`smoke::apart`) by a
driver the workflow driver's thread ticks under the same profile lock, so a run goes on when the
window closes: it picks a free port, carries out setup, steps and teardown
through `smoke::exec` (a process, a shell line, a server kept until the end, a wait, a request),
writes each process's output to `test-runs/<run>/` under the data directory, and moves every
step by a conditional row update so a cancel from `ys` is seen between steps and, while a step
runs, every quarter second. `process.rs` is a child in a process group (Unix) or a job object
(Windows), ended whole; the project setup command uses it too. The process holds a lock file of its
run, `run.lock` in the run's folder, for as long as it lives: a run found running whose lock nobody
holds was interrupted, and the driver ends it and kills the servers it left by pid and start time.
What a window shows of a run is read from its rows and output files (`smoke::progress`), whoever
started it. A message for a busy agent waits in `waiting_messages` (migration 0051) and leaves it just
before it is typed. `smoke::report` is the verdict in words,
for `ys test wait` and, later, a workflow step. Browser steps are not run yet; see
[32-smoke-tests](32-smoke-tests.md).

### Workflow runs

Migrations 0012 and 0013 add the runs of [workflows](21-workflows.md): named sequences of agent work,
written as YAML files in the data directory's `workflows` folder or built in
(`crates/core/src/workflow/`).

```
workflow_runs       id, workflow_id, workflow_name, definition (the file, as it was), project_id,
                    workspace_id (set null), workspace_name, inputs (JSON), status ('queued' |
                    'running' | 'succeeded' | 'failed' | 'cancelled'), requested_by ('app' | 'cli'),
                    error, created_at, started_at, ended_at,
                    context (JSON: the pull request when queued, the workspace's own agent when
                    started; migration 0013)
                    -- unique (workflow_id, workspace_id) while queued or running
workflow_step_runs  run_id → workflow_runs (cascade), step_id, position, action, status
                    ('pending' | 'running' | 'waiting' | 'succeeded' | 'failed' | 'skipped' |
                    'cancelled'), started_at, ended_at, outputs (JSON), note
```

A run is rows, not a thread. `ys workflow run` queues one, after `workflow::runs::queue` has
checked everything; the app carries it out. `workflow::engine::advance` is a pure function from a
run's rows and a view of the world to conditional step moves and effects. `workflow::driver::tick`
applies them, on a thread that ticks every second and wakes when the host reports a session quiet or
exited. A quiet nobody was there to hear is not lost: the daemon remembers each session's last stretch
of work (`SessionInfo::last_work`), for workflows and triggers alike. `yardsort_core::drivers` owns that thread and those of smoke tests, schedules and triggers,
for whoever is their `Home`: the app (`src-tauri/src/drivers.rs`), or with no window the keeper and
`yardsort-host` (`remote_host::windowless`), see [53](53-runs-when-closed.md). Whoever it is holds
`app.lock` in the data directory (`presence`), which is why only one drives a profile's runs, and says
beside it that it carries work out, which is how `ys` knows a run may be queued.

## Remote access (preview: sign-in, pairing, the relay and the phone app's first slices built)

Proposed in [25](Yardsort-Remote-Mobile-Sync-Spec-2026-10-21.md); the records are
[26](26-remote-r0-r1.md) and [27](27-remote-r2.md). The daemon's socket stays local and file-permission protected. Nothing
remote ever talks to it directly. Instead:

- `crates/remote-proto` defines the remote protocol. It is versioned on its own (major 1), with
  JSON requests and replies, binary terminal-output frames, size limits checked before parsing,
  and one id type per kind of thing. It does no I/O.
- `crates/server` is the server: the `yardsort-server` binary, on PostgreSQL, over HTTP
  ([27](27-remote-r2.md)). A person signs in at the server's OIDC provider once per device; the
  server checks the ID token, keeps the account as issuer and subject, and from then on issues
  its own credentials (a 15-minute access, a single-use refresh, retried once if its answer was
  lost), kept only as hashes. The
  provider is never asked again for that device, and revoking it takes effect on its next
  request. It serves sign-in, the device routes, and pairing: a host registers on its account and
  offers a code, a device of the same account redeems it and asks, and the host's person approves
  it at the host. And it is the **relay** (`relay.rs`): host and device each connect out to it over
  a WebSocket with a single-use ticket, and it carries each device's traffic to its host in a
  channel of the host's link, bounded per socket, closing a socket within seconds of its grant,
  device or host being revoked. It keeps nothing but which instance of the server holds which
  host's link: behind Fly.io's proxy, an instance answers a device's request for another's link
  with `fly-replay`, so the server can run as several
  ([27 §12](27-remote-r2.md#12--what-the-ninth-slice-adds)). It tells a host on its link's own
  channel when a device asks to pair, a hint the app follows by asking the server
  ([27 §13](27-remote-r2.md#13--what-the-tenth-slice-adds)). Instances signal each other through
  PostgreSQL's notifications, so a revocation anywhere reaches every live socket at once
  ([27 §14](27-remote-r2.md#14--what-the-eleventh-slice-adds)), and a host link replaced on
  another instance closes at once; rate limits are counted across every instance in the records
  ([27 §15](27-remote-r2.md#15--what-the-twelfth-slice-adds)). It ships as a container image,
  which staging on Fly.io and the self-host recipe
  (`crates/server/self-host/`) both run; staging has run on Fly.io since 2026-10-24
  ([28](28-remote-infrastructure.md)).
- `crates/remote-client` is a device's side of the server's API: signing in through the system
  browser to a loopback listener, refreshing, the device, host and pairing calls, and relay
  sockets. The app uses it as a host (`src-tauri/src/remote.rs`, Settings → Remote, off until the
  person turns it on); `ys` never does.
- `packages/remote-client` is the same device's side in TypeScript, for the phone app (R3,
  [31](31-remote-r3.md)): the protocol's types with the bounds `remote-proto` sets, signing in,
  the session and its refresh, pairing, and relay channels that check every terminal item's
  number and notice a silent link. It is its own Bun project, with no dependencies, under
  MPL-2.0. The fixtures in `remote-proto/fixtures/v1/` pin both sides, and its tests run against
  the real server and host through `crates/server/examples/stand-in.rs`.
- `apps/mobile` is the phone app (R3, [31](31-remote-r3.md)), an Expo app (SDK 58, Expo Router)
  and its own Bun project, MPL-2.0. It reaches servers only through `packages/remote-client`.
  Its screens read a snapshot from `src/lib/accounts.ts`, which signs in through the system
  browser to `yardsort://signed-in` and keeps a profile per server in SecureStore: the server's
  address, the id it gave, this phone's device there and its refresh credential. A pairing link's
  secret is taken before the router reads it, and held in memory. A computer's being online comes
  from a channel held to it while someone is looking, since the server has no presence. Each screen
  reads a computer's workspaces, conversations, activity and approved memory through its own channel,
  and changes nothing there. Only computers' and workspaces' names and branches are kept, in the
  cache folder, per profile and marked with when they were seen. A terminal is drawn by xterm.js in a
  WebView that loads one document shipped with the app and reaches nothing else, spoken to only
  through typed, bounded messages (`src/lib/bridge.ts`). Watching resumes from the last position
  drawn, and never sends anything to the program. Typing goes through a native field and a row of
  keys, only under a lease a person asked for (`src/lib/control.ts`). It is sent once, in order,
  and what may not have arrived is shown, never sent again. Leaving the screen or the app lets go.
  A computer refusing the phone says nothing about why, so the app asks the server, and deletes
  only what the answer settles: that computer's kept entries, or the whole profile if the phone's
  own credential is refused. A screen shows a profile's things only while that profile is in use.
  Its native projects are generated, never committed.
- `crates/remote-host` is the host's outbound connector: it keeps the link to the relay while
  Remote is on, reconnecting with a growing wait, and answers each device's channel on a thread of
  its own with `yardsort_core::remote::serve`. When the link fails, every channel lets go of what
  its device watched and controlled; the terminals are the daemon's and run on. Why the link
  closed or could not open goes to standard error. It gives up only when the server refuses this
  computer (signed out there, or no longer a host), and Settings → Remote then offers only
  **Turn off**.
- `remote_host::windowless` is a host with nobody at a screen, on all three systems: it finds or
  starts the profile's daemon, settles the records, drains the activity inbox, keeps the
  Notifications list and starts agents for a device that asks. `Windowless::drive` makes it the `Home` of
  `yardsort_core::drivers`, which carries work out, and is what lends a device the gates to approve and
  answer it. `yardsort-host serve` is that with an
  operator's control socket and the dashboard around it. Whoever runs it holds the profile's lock,
  and dropping it closes the store and leaves the terminals running, for the next holder.
- `remote_host::keeper` is that host while the app's window is closed: the app's executable again, with
  `--yardsort-keeper`, started by each window that keeps a link. It waits for the profile's lock, which
  the operating system gives it when the window closes or crashes, serves, and lets go when a window
  asks for the profile through `app.show` (`yardsort_core::one_copy`). The lock is what keeps the two
  from presenting one sign-in at once ([52](52-reachable-when-closed.md)). At login the system starts one
  too, from an entry the app writes (`src-tauri/src/at_login.rs`).
- `yardsort_core::remote::host` is this machine as a host: its server, the devices its person
  approved here (kept only when they approve, and only ever removed by what the server says), and
  `CredentialStore`, behind which the app puts the OS credential store and a headless host a
  directory only its owner can read. Credentials never go in the database, settings or a
  terminal's environment.
- `yardsort_core::remote::HostFacade` answers that protocol's reads for one host, checking
  each request against a device's `Grant` (scopes plus projects), which only
  `remote::host::grant_for` hands it. It is built field by field
  from what the app already shows, so paths, argv, environment, labels and command lines have
  nowhere to go. It answers host, workspace, session, activity and approved-memory reads.
  Activity is read only from the `metadata` class, through an allowlist of fields each checked
  again on the way out (`remote/activity.rs`).
- `yardsort_core::remote::serve::Visitor` is one device's channel: its greeting, the grant
  looked up again for every request, and the terminal operations, which outlive a request. A
  device watches a terminal as a numbered viewer of the daemon, resuming where it left off when
  the daemon still keeps what came since, is told who controls it and when its program ends,
  and types under the daemon's lease, held as `device:<id>` and usable only on the channel that
  took it. Terminal control
  goes through the daemon's leases and its single query responder, which are **in the daemon**
  because a lease the app and `ys attach` could bypass would be no lease. A device can also
  follow activity (`activity.subscribe`): the channel keeps only each subscription's position,
  looks in the store for more about every second, and sends it through the facade's allowlist,
  holding back while the device has much waiting
  ([27 §11](27-remote-r2.md#11--what-the-eighth-slice-adds)). A device that may type can also
  start one of the host's harnesses, in a new workspace or an existing one, and upload a file for
  an agent (`remote::start`): the app lends the channel a `Starting` built from its own settings,
  a start answers from a thread of its own, and an upload goes to the profile's `uploads` folder,
  outside every worktree ([31 §19](31-remote-r3.md#19--after-first-real-use-scrolling-starting-work-pictures)).

## The host dashboard (`crates/dashboard/`)

A web page a computer serves to itself for looking after it as a host: its state, its agents, Git
and GitHub, the commands that set it up, a terminal, and on a host its sign-in to a server and
its devices ([47](47-host-dashboard.md)). It is the one part of a
host that listens for connections for longer than a sign-in takes, and it listens on 127.0.0.1
alone.

- **One crate, two programs.** `host-dashboard` holds an `axum` server, the sign-in, the jobs, the
  terminals, the activity record, the tunnel and the page: plain files built into the program,
  with xterm.js kept beside them for the terminal. `yardsort-host serve` serves it
  unless told not to; the app serves it once it is turned on in Settings. Each gives what it
  knows of itself through one trait, `Source`.
- **Who gets in.** A browser signs in with a one-time code, made only where a person is: by
  `yardsort-host dashboard` behind the operator's guard, or by the app's window. Every request is
  refused unless it is addressed to a loopback name or the tunnel's own, comes from the page
  itself, and carries a session.
- **What it adds: that user's own shell.** It runs commands as the host's user, and opens a
  terminal: a login shell in a pseudo-terminal of the dashboard's own, read by a request that
  waits for output, in memory, ended with the host. What the guard keeps for a person at a
  terminal is refused to a command or a terminal the dashboard ran, as to an agent's: each is
  marked, and descends from the host.
- **The page itself pairs, on a host.** `yardsort-host` gives the dashboard a second trait,
  `remote::Remote`: sign in to a server inside the running host, show a pairing offer, answer a
  device, take one off. So a device is let in by whoever holds a dashboard session, which the
  owner chose on 2026-11-19; the app gives none of it, and keeps these in its Settings.
- **What was done is kept**, a sentence each, the last 500, in the profile: never output, a
  code or a token.
- **Beyond the computer**: an SSH forward, or a rustunnel tunnel whose client the host runs as a
  child and reads by its `--json` events. The tunnel's token is rustunnel's own to keep.

## The Floor Manager (`crates/core/src/coordinator/`, `src-tauri/src/coordinator.rs`)

One harness session with a `coordinator` label and no `workspace` label. It is started in
`<data dir>/coordinator`, whose `AGENTS.md` and `CLAUDE.md` Yardsort rewrites at each start and
again when the permission setting changes, describing the level that is set. Its environment
adds `YARDSORT_DATA_DIR` for the profile, `YARDSORT_CONFIG_DIR` for the directory that holds
`settings.toml` (on Linux that is not the data directory), `YARDSORT_COORDINATOR` so `ys`
enforces that level, and puts the folder of the bundled `ys` first on `PATH`. That config
directory is given to this process only: a user-set `YARDSORT_CONFIG_DIR` is removed from every
agent the app launches, and from the daemon. Child agents are not given the marker either. The
level is read from settings
on every `ys` command: read only refuses a start or a write, ask first waits for a yes the window
records, and trusted allows the ones that are not destructive. Delete, close and attach are
refused at every level. It reaches the rest of Yardsort only through `ys`: no new IPC surface
for the agent, and no output read. Everything keyed on a workspace leaves it out because it has
none. The window draws it in a non-modal panel over the status bar's corner, and a confirmation
dialog when one of its commands is waiting. See [37-floor-manager](37-floor-manager.md).

## Assist (optional, off by default)

Where ordinary code cannot tell what a change _means_, Assist asks TypeSafe's **Jev** — a model
that answers typed questions (a yes/no probability, one option out of a set, a level on a scale)
and never generates text. Two features use it: badges on the change list, and composer
suggestions. See [the guide](../guide/assist.md) for the user's view.

Shape of it, and the reasons:

- **Code owns the workflow.** git produces the diffs, `assist::review` asks one narrow question
  per property, and the thresholds that turn a probability into a badge live in Rust. The model
  decides nothing.
- **It never touches the terminal.** Only git diffs, file paths, the workspace's first messages
  and the composer's text are ever sent. Status, readiness and notifications still come from PTY
  activity alone — see the principle in [01-vision](01-vision.md). Whether Jev may ever read a
  screen to explain _why_ an agent went quiet is open question 16.
- **Consent per feature.** `[assist]` in `settings.toml` holds one switch per feature, both
  default false, and each switch names in the UI what it sends. No key, no requests.
- **The key is not settings.** It lives in the OS credential store (`keyring`), with
  `TYPESAFE_API_KEY` as the fallback for systems with no Secret Service. It crosses IPC inwards
  only: the webview can set or forget it, never read it.
- **Nothing is load-bearing.** Every failure degrades to "no badges": a bad key stops a review,
  anything else leaves the files already judged in place. Answers are cached per file content, so
  watching an agent work re-asks only about what changed.
- **A file whose name says "credentials"** (`.env`, `*.pem`, `id_*`…) is flagged by ordinary code
  and its contents are never sent. That check is a plain function with a plain test.
- One request per file, six at a time, diffs truncated: Jev reads 32k tokens of state, and
  [its documented weak spots](https://docs.typesafe.ai/model-jaggedness/jev-1.13) include large
  states full of irrelevant detail.

The model id is pinned (`jev-1.13.0`) rather than `jev-latest`, because the thresholds were chosen
against a specific version. The wording of the questions carries a version too, so cached answers
from older wording are not reused.

### Drafting (`crates/core/src/draft.rs`, `src-tauri/src/draft/`)

The one place Yardsort asks a model to **produce** text rather than judge it. Assist cannot: Jev
answers typed questions and never writes (`assist/jev.rs`), so this is its own module with its own
switch rather than a third Assist feature.

Two backends, agent first:

1. **The workspace's own agent, non-interactively.** Every harness gained `write_args` — the
   print/exec mode each agent already has, verified against its own `--help`
   (`claude --print`, `codex exec`, `opencode run`, `grok --single`). It runs in the worktree, so
   it can see what it is describing, and it is billed to the account the user already uses. No new
   credential, and a custom harness opts in by filling one field.
2. **The user's own Anthropic API key**, raw HTTP to `/v1/messages` (there is no official Rust
   SDK), kept in the credential store beside the TypeSafe key as a second entry.

This is **not** an exception to "never parse agent output". That rule is about deriving status and
readiness from an interactive PTY; this is an ordinary subprocess read through an ordinary pipe,
with the child's pipes drained on their own threads so a hung agent cannot wedge the button.

Nothing is applied automatically: an answer lands in the text box the user was already looking at,
and the commit confirmation still stands between it and git.

## Project cloning and file locations

`Projects::clone_from` validates the clone URL — `owner/repository` and every GitHub spelling
normalized to GitHub; any other host as HTTPS, `ssh://` or `user@host:path`, with subgroups,
and never a local path, `git://`, `http://` elsewhere or credentials in the URL — reserves a
new destination directory, clones with the existing git environment, and registers
the repository only after success. With an `upstream` — a fork's parent, from the list below —
it adds that as a second remote and fetches it, and a fetch that fails does not fail the clone.
The list the dialog offers is `repositories.rs` in the core: the account's own repositories and
collaborations through one `gh api graphql` query, paged, capped at 200, never an error once
`gh` is there; a forge search through `gh api search/repositories` with the text as a parameter;
and `Repositories::mark_projects`, which says which rows are already projects by matching every
remote of each project (`forge::repos_at`, in the order `gh` resolves them) on host, owner and
name. Organisation repositories are
not listed, by measurement ([24](24-repositories.md#what-was-measured)). `repositories::parse_link`
reads an issue's or a pull request's address on any of the forges, and `Link::resolve` matches it
to a project the same way, saying with `listed` whether the match is the remote the views answer
for; `forge_resolve_link` asks `gh` which of the two an `owner/repo#12` is. The frontend's
`followLink` then opens the view on the row, or the browser when there is no row to open on. A failed clone removes only an empty directory; files left
behind are reported and preserved. Cloning runs off the UI thread without holding the
worktree reconciliation lock. The frontend tracks pending command requests for the sidebar;
closing the clone dialog leaves the command running. Completion registers the project but
selects its workspace only while the original dialog is still open.

`workspace_reveal_file` resolves a workspace id and validates its relative path in Rust before
calling the cross-platform opener. Deleted files open the nearest existing parent directory;
existing entries are revealed in the system file manager.

## Workspace file editing

The core's `changes` module classifies bounded file contents as UTF-8 text, supported raster
images (MIME type and base64 bytes), other binary data, or too large. Both git revisions and
working files use this classification. SVG remains text and is previewed through an image element.
The existing CodeMirror view is editable for working files; diff views remain read-only.

`workspace_save_file` resolves the workspace from its id, checks path containment and the original
text, and replaces the file through a temporary file in the same directory, preserving permissions.
It refuses symlinks, git internals, read-only files, binary files and text over 1 MiB. It rechecks
path containment, the resolved destination and disk contents before
replacement; this is not a filesystem transaction with external writers, so another process can
still race the final check and rename. Drafts, including their original text for conflict detection,
are retained through the core's SQLite UI state under workspace/path keys. Frontend writes to these
keys are serialized so older keystrokes cannot overwrite newer drafts.

## Cross-platform notes & risks

| Platform    | Watch out for                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| ----------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Linux**   | WebKitGTK is the weakest webview: xterm.js WebGL can be flaky → auto-fallback to the DOM renderer. Known blank-window issues on NVIDIA/Wayland (`WEBKIT_DISABLE_DMABUF_RENDERER=1`). The AppImage must not bundle `libwayland-client` — Tauri CLI 2.12's bundler leaves it to the system; older bundles stopped Mesa loading on current distributions, which put WebKit on the wrong GPU or no GPU (see [07](07-terminal-benchmarks.md#the-appimage-2026-10-21)). Its launcher used to force X11, and `display.rs` still puts that back on Wayland; `env.rs` keeps the AppImage's variables out of sessions and out of the version an in-app update starts (`updates.rs`); the old mount stays mounted under the new process, and anything the new bundle dropped would otherwise still load from it. Test on Hyprland (tiling, fractional scaling). Ship AppImage + deb + rpm, plus an AUR package. |
| **macOS**   | PATH resolution (above). Code signing + notarization needed for a painless install. Universal binary.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| **Windows** | ConPTY quirks (resize reflow, exit detection, the startup cursor query above, `ClosePseudoConsole` blocking — so teardown runs off-thread, `portable-pty` 0.9 reporting a successful kill as an error), needs Win10 1809+. WebView2 runtime bootstrapper. Path length. `git` must be installed — detect and guide. Harness CLIs may be `.cmd` shims (npm) which need `cmd /c` to spawn. Some harnesses officially support Windows only via WSL — see open questions.                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| **All**     | Keybindings: `Mod` = Cmd on macOS, Ctrl elsewhere — but Ctrl+C/V/etc. belong to the TUI. Copy/paste in the terminal needs per-OS conventions (Ctrl+Shift+C/V on Linux/Windows).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |

The PTY + webview terminal path is the highest-risk piece and the one most likely to differ per OS,
which is why the [roadmap](05-roadmap.md) proves it on all three platforms before anything else.

## Repo layout

```
yardsort/
├─ Cargo.toml                # cargo workspace root (shared target/, lints, release profile)
├─ docs/
├─ src/                      # frontend
│  ├─ features/{shell,sidebar,workspace,changes,…}/
│  ├─ lib/ipc.ts             # the only module that talks to the core
│  ├─ lib/bindings.ts        # generated by tauri-specta — do not edit
│  └─ stores/
├─ src-tauri/                # the Tauri app crate: webview, commands, watcher, Assist
│  ├─ src/commands.rs        # the IPC surface, thin
│  └─ tauri.conf.json
├─ crates/
│  ├─ core/                  # store, git, projects, workspaces, settings, harnesses,
│  │  │                      # launching, the daemon client — no Tauri (M10)
│  │  └─ migrations/
│  ├─ pty-host/              # owns the sessions; no Tauri deps (M1)
│  ├─ pty-ipc/               # the wire: framing, the daemon loop, the client (M9)
│  ├─ remote-proto/          # the remote protocol's types and limits; no I/O (M26)
│  ├─ remote-client/         # a device's side of the server: HTTP and relay sockets (M26)
│  ├─ remote-host/           # the host's connector to the relay (M26), and a host with no window
│  ├─ dashboard/             # the host dashboard: its server, sign-in, jobs, tunnel, page (M35)
│  └─ server/                # the remote server: sign-in, devices, pairing, relay (M26)
├─ packages/
│  └─ remote-client/         # a device's side in TypeScript, for the phone app; MPL-2.0 (R3)
├─ apps/
│  └─ mobile/                # the phone app, Expo; MPL-2.0 (R3)
└─ .github/workflows/        # check + bundle matrix: ubuntu, macos, windows
```

TypeScript IPC types are generated from Rust with `tauri-specta`, so the boundary can't drift; CI
fails when the checked-in bindings are stale.

## Keyboard navigation and first-launch tour

`src/lib/shortcuts.ts` defines the command IDs, defaults, validation and platform-aware key
matching. The shell dispatches saved bindings through `features/keyboard/commands.ts`; the
palette calls the same actions. Workspace selection uses the existing sidebar action, so its
shell/session behavior is shared. The shortcut listener yields to dialogs and menus, and leaves
modified arrows to editable controls except xterm’s helper textarea. Disabled commands do not
consume their keys. Copy,
paste and save keys are reserved; unmodified terminal keys remain outside the app dispatcher.

The preferences store mirrors `keyboard.bindings` and `onboarding.welcomeSeen` from the core's
existing SQLite `ui_state` commands through `ipc.ts`. Saves update the cache only after core
success, and the UI reports failures. No migration or localStorage preference is needed. The
tour waits for successful preference loading before offering the invitation. Accepting or
skipping it records the choice; replay uses transient layout state. Tour steps highlight real
panels without starting agents or creating projects, restoring the original collapsed panels
when the tour closes. Shared modal focus handling traps Tab and restores the previous control.

Binding loading reserves valid saved choices before filling missing defaults. Default collisions
leave only the affected command unassigned; invalid individual entries and duplicate saved keys
are recovered locally. The preferences cache carries a recovery notice into Keyboard settings.
Malformed JSON or a non-object map activates defaults with a notice. Recovery does not write to
the core: the user reviews and saves the result, which clears the notice only after success.
