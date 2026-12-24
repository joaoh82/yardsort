# Working on Yardsort

Instructions for AI coding agents (and a fair summary for humans). Yardsort is a Tauri 2
desktop app — Rust core, React + TypeScript frontend — that runs terminal coding agents in
parallel git worktrees on Linux, macOS and Windows. Read [CONTRIBUTING.md](CONTRIBUTING.md) for
the code layout and [docs/design/03-architecture.md](docs/design/03-architecture.md) for how it
fits together.

## A second, private repository

The managed service's private parts live in **`joaoh82/yardsort-cloud`** (private): sign-up,
plans and billing (Stripe), the entitlements service the server asks, and later the operator
console. What goes where is settled in
[docs/design/30-open-source-and-managed.md](docs/design/30-open-source-and-managed.md) §3.

- This repository stays public-safe: no prices, plan limits, fraud rules or customer detail here,
  in its issues or in its pull requests. Those belong in `yardsort-cloud`.
- The seam between them is public and lives here: the entitlements interface
  (`crates/server/src/entitlements.rs`) and the operator endpoints (`POST /v1/operator/account`).
  Change the seam here first, then `yardsort-cloud`.

## Documentation is part of the change — always

**Keep the docs up to date. A change that alters what a user sees or does is not finished until
the documentation says so, in the same commit or pull request.**

- `docs/guide/` and `docs/quick-start.md` describe every part of the app in detail. New feature,
  changed behaviour, renamed button, new shortcut, new setting, new error a user can hit → update
  the matching guide. A new area of the app gets a new guide, linked from `docs/README.md`.
- `README.md` — the highlights, install table and quick start must stay true.
- `CHANGELOG.md` — add a line for anything a user would notice, under the next version.
- `docs/design/` — architecture, the harness model, the roadmap (tick milestones, record what was
  found) and open questions (strike the ones that get settled).
- `website/` is the project site. It renders `docs/quick-start.md`, `docs/guide/` and
  `CHANGELOG.md` directly, so those need no second edit — but a new guide page needs a line in
  `website/src/lib/docs.ts`, and the landing page's own copy (`website/src/components/landing/`)
  repeats the README's claims: platforms, install methods, what is pending. Change them together.
  `just site-check` builds every page.
- Screenshots live in `docs/images/`. Retake them when the UI they show changes noticeably. They
  must never show a real user's name, paths, projects or account details. Take them with
  `scripts/screenshots.sh` (`setup`, `seed`, `shoot`): a throwaway profile alone still leaks agent
  install paths, the TypeSafe key and whatever is behind the window, and the script's header says
  how it stops each. Never press Forget on the TypeSafe key to hide it.
- Before finishing, reread the docs you touched against the code. Do not document behaviour you
  have not verified.

## Commands

```sh
just dev              # run the app with hot reload
just check            # formatting, lints, types, all tests — run before every commit
just bindings-check   # generated TS bindings are current — CI runs it, `check` does not
just lint-windows     # clippy the PTY crate for Windows from any OS
just fmt              # format everything
```

`src/lib/bindings.ts` is generated from the Rust commands (`cargo test` or `just dev` rewrites
it). Never edit it by hand; commit it when it changes.

## Rules that are easy to break

- **Three platforms, always.** No feature is done until it works on Linux, macOS and Windows. CI
  runs all three; platform-only code paths (`#[cfg(windows)]`, ConPTY, `Path` vs `PATH`) have
  bitten before. `just lint-windows` catches some of it locally.
- **The frontend holds no truth.** State lives in the Rust core and the SQLite store. Only
  `src/lib/ipc.ts` talks to the core.
- **Never parse terminal output.** Status, readiness and notifications come from PTY _activity_
  and, where the user turned capture on, the agents' own hooks (`agent_events`). Capture is off by
  default, so anything built on hooks needs a fallback from the terminal alone, and its guide says
  what needs the switch.
- **Programs are spawned with an argv array, never through a shell string.**
- **Never destroy user work silently.** Deleting or archiving keeps the branch; uncommitted
  changes need a second, explicit confirmation, and a test that a "no" is respected.
- **App shortcuts live behind Mod** (`⌘`, or `Ctrl+Shift` elsewhere). Plain `Ctrl`+letter
  belongs to the program in the terminal.
- **Migrations are append-only.** Never edit a shipped file in `crates/core/migrations/`.
- **Tests exercise the real thing**: real git repositories in temp dirs, real processes in real
  PTYs, UI through Testing Library. A test should fail without the change it covers.
- Zustand selectors must return stable values — select the array, derive (`filter`/`map`)
  outside. A selector that builds a new array re-renders forever.

## Trying the app without touching real data

A development build never opens the real profile on its own: without `YARDSORT_DATA_DIR` it uses
`dev.yardsort.app.development`, beside the real one. This matters because a development build can
carry migrations no release has, and a database it upgrades is one the installed release refuses.
Give each worktree its own profile, since branches add migrations too:

```sh
YARDSORT_DATA_DIR=/tmp/ys YARDSORT_WORKTREE_ROOT=/tmp/ys-wt just dev
```

Pointing `YARDSORT_DATA_DIR` at the real profile still works, and still upgrades it, as long as
Yardsort is not open on it: one copy runs per profile, and a second brings up the first's window.

A git worktree you make yourself belongs **outside** the worktree root (`~/yardsort` by default).
Yardsort adopts any worktree it finds under there, and it then shows as a workspace in the sidebar.

`YARDSORT_YS_DIR=/tmp/ys-bin` keeps **Install ys** away from real places too; it otherwise writes to
`~/.local/bin`, `/usr/local/bin` or the user's `PATH`.

If you are yourself running inside Yardsort, run the checks without its session variables, or tests
that assert none is set fail:

```sh
env -u YARDSORT_RUN_ID -u YARDSORT_WORKSPACE_ID -u YARDSORT_SESSION_RECORD_ID just check
```

If the app is started from a terminal that is itself inside an agent, that is fine: the launch
environment drops the enclosing agent's session markers (see `crates/core/src/env.rs`).

## Sharing the machine and the branch

- Other agents work in other worktrees on this machine, and a reviewer agent may work in yours.
  Commit with explicit paths after `git status`, never `git commit -a`, and `git fetch` and
  `git log` first: a reviewer can push to your branch while you work.
- Never `pkill` by name; other worktrees run processes with the same names. Find your own pid
  (`pgrep -f`, then check `/proc/<pid>/cmdline`) and kill that.
- CI has timing-dependent tests on all three platforms. When a job fails in code the change did not
  touch, rerun it (`gh run rerun <id> --failed`) before looking for a cause.
