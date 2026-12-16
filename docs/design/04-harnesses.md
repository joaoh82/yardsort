# 04 — Harnesses

A **harness** is a terminal coding agent. To Yardsort it is pure configuration: a command plus
argument templates for the handful of things we need to do with it. Every supported agent has the
same shape because they all run in a terminal and all take roughly the same startup options.

## What we need from a harness

| Action                                                 | When                                                    |
| ------------------------------------------------------ | ------------------------------------------------------- |
| **Start** with an initial prompt (plus model / effort) | New workspace, new session                              |
| **Start** with no prompt                               | Empty composer, `local`                                 |
| **Resume** a previous session                          | App restarted, or harness exited and user clicks Resume |
| **Fork** a previous session                            | User wants to branch the conversation                   |

## Definition

Stored in the settings TOML; this is what the Settings → Harnesses form edits.

```toml
[[harness]]
id          = "claude"                 # stable key, referenced by sessions
label       = "Claude"                 # shown in the UI
command     = "claude"                 # resolved against the login-shell PATH
enabled     = true

base_args   = []                                   # always passed
auto_args   = ["--permission-mode", "auto"]        # passed while auto_mode is on
auto_mode   = false                                # the user's choice; off by default
model_args  = ["--model", "{model}"]               # omitted when model = default
effort_args = ["--effort", "{effort}"]             # omitted when effort = default
efforts     = ["low", "medium", "high", "xhigh", "max"]
models      = ["fable", "opus", "sonnet"]          # beside what the agent lists; free text allowed

session_args = ["--session-id", "{session_id}"]    # omitted unless session_id_mode = "assigned"
context_args = ["--append-system-prompt", "{context}"]  # background context; see doc 29
resume_context_args = ["--system-prompt-snapshot", "off", "--append-system-prompt", "{context}"]
prompt_args = ["{prompt}"]                         # omitted when there is no opening message
resume_args = ["--resume", "{session_id}"]
fork_args   = ["--resume", "{session_id}", "--fork-session", "--session-id", "{new_session_id}"]

prompt_transport = "argv"              # "argv" | "stdin"
session_id_mode  = "assigned"          # "assigned" | "latest-in-cwd"

[harness.env]                          # optional extra environment
```

The user's description of the reference app's settings maps directly: _label_, _command_,
_prompt-only args_ → `prompt_args`, _resume args_, _fork args_, _prompt transport_, _restore
defaults_. `model_args` / `effort_args` are our addition so the composer's pickers work without
every harness needing hand-written templates.

### Templating rules

- Args are an **array**; each element is one argv entry. Placeholders are substituted _inside_ an
  element and never re-split, so a prompt with spaces, quotes or newlines is always exactly one
  argument. No shell is involved.
- The settings form may show/edit args as a single shell-like line for convenience, parsed with
  shlex rules into the array — but the array is what is stored and executed.
- Placeholders: `{prompt}` `{model}` `{effort}` `{session_id}` `{new_session_id}` `{context}`
  `{workspace}` `{worktree}` `{branch}`.
- An arg group whose placeholder has no value is dropped whole (no model chosen → no `--model`).
- Final argv to start = `command` + `base_args` + `model_args` + `effort_args` + `session_args` +
  `prompt_args`; to resume or fork, `resume_args` / `fork_args` take the place of the last two.
  With `auto_mode` on, `auto_args` follow `base_args` when starting, and come **last** when
  resuming or forking, because Codex resumes with a subcommand that reads its own options.
  `write_args` one-shots (drafting a commit message) never get them: they run no tools.
  The session id has a group of its own so that an empty prompt drops only the prompt.
  `context_args` sit between `session_args` and `prompt_args` when starting. They carry the user's
  standing instructions (`crate::instructions`, [guide](../guide/instructions.md)) and, after them,
  the note about the workspace's other conversations
  ([29](29-conversation-context.md#slice-2-what-shipped)). A harness without them gets the
  instructions after the first message, like the note. Resumes pass the instructions too wherever
  `resume_context_args` are set, so a prompt rebuilt for the note never drops them. A record
  remembers whether it or its parent ever received them (`sessions.given_instructions`,
  migration 0049). Every later resume or fork can then override Claude Code's original snapshot
  even after all rules are off. The prompt moves to stdin when it and the background context
  together would pass `MAX_ARGV_PROMPT`. Windows also checks the expanded arguments, allowing
  for quoting, UTF-16 and flags added at launch.
  On a resume or fork, `resume_context_args` come after the resume or fork args: the same as
  `context_args` for an agent that builds its system prompt at each launch (OMP, pi); for Claude
  Code, `--system-prompt-snapshot off` first, since it otherwise sends the prompt a conversation
  began with. Empty for Codex and Grok, which keep that prompt whatever they are passed.
- Braces that are not one of our placeholders are literal, so JSON can be passed in an argument.
- Built-in definitions are compiled in. User edits are stored as overrides, so **Restore defaults**
  is just "delete the override", and new app versions can ship corrected defaults.

### Prompt transport

- **`argv`** — the prompt is substituted into `prompt_args`. Simple and reliable. Default.
- **`stdin`** — the harness is started without the prompt, which is then pasted into the terminal
  and submitted. For harnesses with no prompt argument.

  "Ready" means: the program has printed something, then stayed quiet for `stdin_ready_ms`
  (default 1500) — a TUI that has drawn itself and is waiting. We never parse what it printed. If
  it never settles, the prompt is pasted after 20 s anyway rather than lost; if it exits first,
  nothing is sent. The paste is bracketed when the program enabled bracketed paste (so newlines
  stay part of the message), otherwise sent as typed input; Enter follows 150 ms later, because
  some TUIs drop an Enter that arrives glued to a paste.

  Limitation: if the harness opens with a dialog (folder trust, login), the paste lands there.

Automatic fallback: a prompt longer than 24 000 characters on Windows (100 000 elsewhere) is
delivered over `stdin` even for an `argv` harness, because the OS would otherwise refuse to start
the process at all.

### Session ids

Resume and fork need the harness's own session id. Two strategies:

- **`assigned`** — we generate a UUID and pass it at start. Deterministic; preferred where supported.
- **`latest-in-cwd`** — the harness picks its own id, so we resume "the most recent session in this
  directory". This is safe _because every workspace has a unique worktree path_. Its limit: with
  several sessions in one workspace only the newest is addressable. Later we can recover the real
  id from the harness's session store.

## Verified defaults

Checked against the CLIs installed on the planning machine on 2026-09-17 (`--help` output, not yet
exercised end-to-end). Re-verify during M4; these flags move.

|                   | **Claude Code** 2.1.273                              | **Codex** 0.154.0                       | **Grok** 1.0.30                                      | **OpenCode** 1.18.31            |
| ----------------- | ---------------------------------------------------- | --------------------------------------- | ---------------------------------------------------- | ------------------------------- |
| command           | `claude`                                             | `codex`                                 | `grok`                                               | `opencode`                      |
| model             | `--model {model}`                                    | `-m {model}`                            | `-m {model}`                                         | `-m {model}` (`provider/model`) |
| effort            | `--effort {effort}`                                  | `-c model_reasoning_effort="{effort}"`  | `--reasoning-effort {effort}`                        | — (no flag)                     |
| effort values     | low, medium, high, xhigh, max                        | _verify_                                | _verify_                                             | n/a                             |
| prompt            | positional `{prompt}`                                | positional `{prompt}`                   | positional `{prompt}`                                | `--prompt {prompt}`             |
| assign session id | `--session-id {uuid}`                                | —                                       | `--session-id {uuid}`                                | —                               |
| resume            | `--resume {session_id}`                              | `resume {session_id}` / `resume --last` | `--resume {session_id}`                              | `--session {id}` / `--continue` |
| fork              | `--resume {id} --fork-session --session-id {new_id}` | `fork --last`                           | `--resume {id} --fork-session --session-id {new_id}` | `--continue --fork`             |
| session_id_mode   | assigned                                             | latest-in-cwd                           | assigned                                             | latest-in-cwd                   |

Notes:

- Codex `resume` / `fork` are **subcommands**, not flags — which is exactly why resume and fork are
  full arg lists rather than "extra flags appended to the start args". `resume --last` filters by
  cwd by default (there is an `--all` flag to disable that), which is what makes `latest-in-cwd` work.
- Claude and Grok both have their own `--worktree` flag. We don't use it: Yardsort owns worktree
  creation so behaviour is identical across harnesses.
- **Gemini CLI** (0.60.0) is also installed and fits the same shape — `-m`, `-i {prompt}` for
  "prompt then stay interactive", `--session-id`, `--resume latest`. A possible future default.
- Permission / approval modes are **off** by default. Since 2026-10-01 each built-in carries the
  flag for its _auto_ mode in `auto_args` — the agent acts on its own but keeps some check on
  what it does — and Settings → Harnesses has an "Always start in auto mode" switch that passes
  it. Checked against `--help` of Claude Code 2.1.284, Codex 0.159.0, Grok 1.0.44, OpenCode
  1.18.31, OMP 18.3.2 and Cursor Agent 2026.09.23:

  | Harness  | `auto_args`              | Why this one                                                                                                        |
  | -------- | ------------------------ | ------------------------------------------------------------------------------------------------------------------- |
  | Claude   | `--permission-mode auto` | Its own auto mode. Not `bypassPermissions`.                                                                         |
  | Grok     | `--permission-mode auto` | Same mode names as Claude.                                                                                          |
  | Codex    | `--approve-for-me`       | Approvals go through automatic review in the workspace-write sandbox. `resume` and `fork` take it too.              |
  | OpenCode | `--auto`                 | Its only switch: approves what is not explicitly denied — broader than the others; deny rules still hold.           |
  | OMP      | `--approval-mode=write`  | Approves reads and edits, still asks before exec tools (bash, eval, browser, task). `--auto-approve` would be yolo. |
  | Cursor   | `--auto-review`          | A classifier runs safe tool calls and prompts for the rest. `--force`/`--yolo` would run everything.                |
  | Pi       | —                        | Pi asks no permission questions, so there is nothing to switch.                                                     |

### OMP, Cursor and Pi

Added on 2026-09-24, checked against OMP 18.1.19, Cursor Agent 2026.09.23-86fc751 and Pi
0.87.1 `--help`, plus the official [OMP CLI reference](https://omp.sh/docs/cli),
[Cursor parameters](https://cursor.com/docs/cli/reference/parameters) and
[Pi CLI reference](https://pi.dev/docs/latest/cli). These checks verify the flags, not a
provider-authenticated end-to-end conversation.

|                   | OMP                                               | Cursor            | Pi                                                  |
| ----------------- | ------------------------------------------------- | ----------------- | --------------------------------------------------- |
| command           | `omp`                                             | `cursor-agent`    | `pi`                                                |
| model             | `--model {model}`                                 | `--model {model}` | `--model {model}`                                   |
| effort            | `--thinking {effort}`                             | —                 | `--thinking {effort}`                               |
| effort values     | off, minimal, low, medium, high, xhigh, max, auto | —                 | off, minimal, low, medium, high, xhigh, max         |
| prompt            | `-- " {prompt}"`                                  | `-- {prompt}`     | `-- " {prompt}"`                                    |
| assign session id | —                                                 | —                 | `--session-id {session_id}`                         |
| resume            | `--continue`                                      | `--continue`      | `--session {session_id}`                            |
| fork              | —                                                 | —                 | `--fork {session_id} --session-id {new_session_id}` |
| session_id_mode   | latest-in-cwd                                     | latest-in-cwd     | assigned                                            |
| write             | `--print --no-session -- " {prompt}"`             | — (disabled)      | `--print --no-session -- " {prompt}"`               |

Cursor's installer also exposes `agent`; the more specific `cursor-agent` avoids confusion
with other tools and the `cursor` editor launcher. Users can override the command in settings.
OMP's documented fork option requires an agent session id, which Yardsort does not have, and
is absent from the checked version's help; its Fork template stays empty. Cursor has no
verified fork flag. Pi can choose the new id on a fork, so the fork stays addressable.
OMP and Pi drafting runs use `--no-session` to avoid replacing the latest interactive session.
OMP and Pi treat an argument beginning with `@` as a file attachment even after `--`.
Their prompt templates prefix a literal space (the quotes in the table denote one argv entry).
Cursor drafting is disabled: there is no verified ephemeral print mode, and a saved draft chat
could replace the `--continue` target. This also avoids headless trust failures in fresh worktrees.
Model names are free text for all three; no provider-specific model suggestions are imposed. Since
2026-12-12 their own lists are offered: see below.

### Asking an agent for its models

Added on 2026-12-12 (`crates/core/src/models.rs`). A list shipped with Yardsort is out of date within
weeks and knows nothing of the account, so each built-in is asked when the composer shows it:

| Agent       | Version checked    | Asked with                                                              |
| ----------- | ------------------ | ----------------------------------------------------------------------- |
| Claude Code | 2.1.346            | an `initialize` control request on `--print --input-format stream-json` |
| Codex       | 0.177.3            | `debug models` (JSON; `visibility: "list"` only)                        |
| Grok        | 1.0.106            | `models`                                                                |
| OpenCode    | 2.5.1              | `models`, with `--standalone` on version 2                              |
| OMP         | 19.5.1             | `models --json`                                                         |
| Cursor      | 2026.11.05-86047df | `models` (read from its code: it was signed out, so not run)            |
| Pi          | 1.10.0             | `--list-models`                                                         |

- None of these sends a prompt. Claude Code has no listing command; the control request is how its
  SDK learns the same thing, and the conversation ends there. It runs `SessionStart` hooks and MCP
  servers unless told not to, so it gets `disableAllHooks` and `--strict-mcp-config`.
- `opencode models` on version 2 starts the shared background service and leaves it running;
  `--standalone` does not.
- The id passed is the exact one (`claude-opus-5-5`), not the alias (`opus`), which becomes another
  model later. The alias still names the row and can be typed.
- The formats are not promised to anyone. One that is not understood, a failure, or no answer in 15
  seconds leaves the settings' own `models`, with the reason shown. `cargo test -p yardsort-core
real_agents -- --ignored --nocapture` asks the agents installed, to check them again.
- **Opening the composer must not run a project's code.** Checked on 2026-12-12 with a project that
  marks a file when its code runs: listing models there ran Claude Code's `apiKeyHelper` (with hooks
  off), OpenCode's `.opencode/plugin` and OMP's `.omp/extensions`. So Claude Code gets
  `--setting-sources user`, and OpenCode, OMP, Grok, Cursor and Pi are asked in the home folder. The
  project's `availableModels`, and its OpenCode providers, are read from its files as data. What other
  project config says about models (OMP's, for one) is not reflected.
- Claude Code uses model-only `--settings`, merged with the model limits and hook settings, and
  `--setting-sources`. Codex receives config and profile arguments before its listing command.
  A Claude settings override with other fields uses the configured suggestions, so credentials
  and commands from a file stay out of the probe's arguments.
  Codex 0.177.3 refuses `--profile` there, so the picker falls back to configured suggestions.
  OpenCode accepts an explicit `--standalone`. Other base arguments on these non-Claude
  listings also use the fallback, since a subcommand or prompt argument could start a session.
- An OpenCode whose version cannot be told (a renamed wrapper) is not asked.
- The models a built-in ships with (`fable`, `opus`…) stand in for a missing list; they are not
  added to one the agent gave, which may be restricted. Models the user added are.
- It is for built-ins only: a custom harness's program is never run to find out.
- **On another computer**, that computer asks its own agent with the same code, through
  `harness.models` ([44](44-other-computers-like-local.md#the-models-an-agent-has-there)).
- Not done: efforts per model, which Claude Code and Codex both report.

## Settings

**Settings → Harnesses** (`Mod+,`). The list shows every harness with a status dot (installed /
disabled / not found) and whether it is `modified` or `custom`. The form edits one definition:

- Argument groups are edited as one shell-like line each (`-c 'key="{effort}"'`). That is notation
  only — what is stored and run is the array, and no shell is involved. An open quote is reported
  on the field and blocks saving.
- **What will run** shows the exact `start`, `resume` and `fork` command lines for sample values,
  computed by the core from the unsaved form — the fastest way to debug a template.
- **Test launch** starts the unsaved definition, with no prompt, in the home directory.
- **Restore defaults** (built-ins) deletes the override. **Delete harness** removes a custom one.
- **Add custom harness** for anything else that runs in a terminal.

### Preserving custom definitions across upgrades

Saved entries now record `builtin = true` or `builtin = false`. Legacy entries without this
marker are built-in overrides only for the four original IDs (`claude`, `codex`, `grok`,
`opencode`). Other unmarked entries stay custom, including `omp`, `cursor` and `pi`; their
missing fields are filled from the blank custom template. A custom entry shadows a built-in
with the same ID, preserving the session references without renaming anything. Saving keeps
this provenance; deleting the custom entry exposes the built-in. An unchanged built-in still
needs no saved entry.

### The file

`settings.toml` lives in the OS config directory (next to the database when
`YARDSORT_DATA_DIR` is set). It is meant to be readable and hand-editable:

```toml
[workspaces]
worktree_root = "/data/worktrees"      # default: ~/yardsort
branch_prefix = "ys"                   # "" for none

[[harness]]                            # a built-in: only what differs is stored
id = "claude"
base_args = ["--append-system-prompt", "Be brief."]

[[harness]]                            # an id Yardsort does not ship is a custom harness
id = "aider"
label = "Aider"
command = "aider"
prompt_args = ["--message", "{prompt}"]
```

Unknown keys are ignored, so a file from a newer version still loads. It is written atomically.
A file that cannot be parsed is **never overwritten**: defaults are used, the problem is shown in
Settings, and the first save moves the file aside as `settings.toml.unreadable`. Comments are not
preserved when the app saves.
