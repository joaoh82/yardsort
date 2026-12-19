# Workspaces

A **workspace** is one line of work inside a project: a git branch, checked out in its own folder
(a [git worktree](https://git-scm.com/docs/git-worktree)), with the terminals running in it.
Separate folders keep each task's file changes apart. Agents started in the same workspace share
its files, and changes on different branches can still conflict when you merge them.

Workspaces are plain git. Everything Yardsort does you can inspect with `git worktree list` and
`git branch`, and nothing stops you using those folders from any other tool.

## Starting one: the composer

Press **+** on a project row, or `Ctrl+Shift+N` / `⌘N` for the project you are in.

![The composer](../images/composer.png)

| Field       | What it does                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| ----------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Message** | The agent's first prompt. `Enter` starts, `Shift+Enter` makes a new line. Leave it empty to just open the agent. Drop a file here to insert its path — see below. After **Hand off…** it starts as what Yardsort recorded about the workspace — see [handing work to another agent](terminals-and-sessions.md#handing-work-to-another-agent). After **Fork into new workspace…** it starts empty, and the record goes after it — see [Fork](#fork-into-new-workspace). |
| **Harness** | Which agent to run. The list comes from [settings](settings.md).                                                                                                                                                                                                                                                                                                                                                                                                       |
| **Model**   | Which of the agent's models to start with, by name: _Opus 5.5_, _GPT-6.2-Sol_. See [Picking a model](#picking-a-model). _Default_ lets the agent use its own: no flag is passed at all.                                                                                                                                                                                                                                                                                |
| **Effort**  | Offered only for agents that have the concept.                                                                                                                                                                                                                                                                                                                                                                                                                         |
| **Branch**  | Under _New branch from_, pick the branch to start from. Under _Open existing branch_, pick a branch to check out in a workspace as it is — no new branch is made.                                                                                                                                                                                                                                                                                                      |
| **Name**    | The new workspace's folder, and its branch after the prefix. Filled in as you type — see [How a workspace is named](#how-a-workspace-is-named) — and yours to change. Shown only when a new branch is made: a task names its own workspace, and an existing branch is named after itself.                                                                                                                                                                              |

### Picking a model

Press **Model** for the models the agent has, each with its name and, on the right, the exact id
it is started with. Type to narrow the list by any part of the name or id. A name or id
typed in full comes first, so `opus 5` and `Enter` picks _Opus 5_, not _Opus 5.5_.

Yardsort asks the agent itself, so the list is the one for the version you have installed and the
account and providers it is set up with. No prompt is sent. While the agent answers, which takes
about a second, the models in its [settings](settings.md) are offered. A list is kept for ten
minutes, so a model that has just come out can take that long to appear.

- **An exact model is picked, not "the newest".** _Opus 5.5_ starts Claude Code with
  `claude-opus-5-5`, and still does after a newer Opus comes out. To follow the newest instead,
  type its alias, `opus`, and choose **Use “opus”**. The button then shows `opus`, and reopening
  the list puts the checkmark beside that alias.
- **The project's limits hold.** A list keeps to the models the project's Claude Code settings
  (`availableModels`) or OpenCode config (`enabled_providers`, `disabled_providers`, and models of
  its own `provider` entries) allow. Yardsort reads those settings as data. OpenCode, Grok, OMP,
  Cursor and Pi list models from your home folder, so their project-local plugins stay unloaded.
- **Harness arguments can change the list.** The picker uses a model-only Claude Code `--settings`
  file and Codex's `-c` configuration overrides. When the listing command cannot use the harness's
  arguments, the picker explains why and shows its configured suggestions.
- **Any name can be used.** Type one that is not listed and choose **Use “…”** at the end of the
  list.
- **When the agent gives no list**, the reason is under the list, in the agent's words: Cursor, for
  one, lists nothing until you have signed in with `cursor-agent login`. The models in its settings
  are offered, and any name can be typed. An agent you added yourself is not asked: list its models
  in its settings.

Under the pickers, **Import worktrees…** opens the same dialog as the project menu, for worktrees
that already exist — see [Worktrees made elsewhere](#worktrees-made-elsewhere).

When this computer is signed in to reach other computers with [Remote](remote.md), the composer's
title ends in where the workspace will run: _New workspace in project on **This computer**_. Press
it to run the workspace on a computer you are paired with instead — see
[Run on](remote.md#run-on). Without Remote the title is as before.

When the project [shares its memory](memory.md#giving-agents-the-memory), a line under the pickers says its approved entries go after your message — or, while nothing is approved yet, that the agent will be asked to propose some — **Show** reads what is added, and unticking leaves it out of this one launch. Your message stays the task on record.

Started in a workspace that already has another conversation, in a project that
[shares conversations](memory.md#sharing-conversations), another line says the agent will be told
it can read them — as background context for Claude Code and Codex, otherwise after your message
— with **Show** for the note and what it reads, and a box to leave it out of this launch. See
[what agents can read of each other](terminals-and-sessions.md#what-agents-can-read-of-each-other).

Under the pickers, the composer also shows your history with the agent you picked, across your projects — _kept 3 of 5_, or _too few to say yet_ — from the [outcomes](outcomes.md) you have recorded. It is shown, never used to choose for you.

Under those, **When something happens in the new workspace** lists the
[ready-made triggers](triggers.md#ready-made-triggers) — review the work when the agent says it is
done, address reviews, fix failing checks, and the rest — each with a box to tick and its one
question beside it, such as who reviews. Each one ticked becomes a trigger on the new workspace
before its agent starts. They are not offered when running in a workspace that already exists.

Your last choices are remembered per project, the ticked triggers among them. With
[Assist](assist.md) switched on, a line under the pickers may offer a harness and an effort for what
you are typing; **Use** applies it, and ignoring it does nothing.

**Drop a file on the composer** to put its path in the message, at the cursor, so the agent starts
already pointed at it. Drop several and each path is added, separated by spaces. The composer is
outlined while the file is over it. The path is written as plain text in the prompt, and one that
contains a space is quoted. The same gesture on a
[terminal](terminals-and-sessions.md#typing-to-an-agent) pastes the path into a program that is
already running, quoted for the shell.

**Nothing is created until you press Start** —
cancelling (`Esc`) leaves no trace.

On Start, Yardsort:

1. names the workspace as the **Name** field shows, making it unique if needed (`-2`, `-3`…);
2. runs `git worktree add` with a new branch, `ys/smarter-workspace-names` by default;
3. starts the agent there with your message.

### How a workspace is named

A folder and a branch cannot be renamed under a running agent, so the name is settled in the
composer, where you can see it, before anything is made.

**From your words.** As you type, the field fills with words from your message. This looks for an
explicit task, including after introductory background — `I've been looking at the settings
screen. Could you please add dark mode?` becomes `add-dark-mode` — skips fenced code and common
request lead-ins, then keeps up to four words and 32 characters. Nothing leaves the machine. A
message with no usable words gets a railway station name.

**By a model.** Words from the message are often the wrong words: a message that begins "Improve
automatic generation of workspace and branch names…" says what to do, not what it is about. With
[writing by a model](assist.md#writing-commit-messages-pull-requests-and-workflows) switched on
and something able to write, a model is asked once typing pauses for a second and a half — never
more than one request at a time — and its name replaces the words: `smarter-workspace-names`. The
line beside the field says **named by** whoever answered. A name is shown only for the message it was given: change the
message and the field shows your words again until the model has answered for the new one.

- **Your Anthropic API key goes first** when there is one, because a single request is quicker
  than starting an agent; otherwise **the agent you picked** answers in its non-interactive mode,
  run in the project's folder, or the first other agent that can write.
- **What is sent:** the project's name, the names of its other workspaces (so it picks a
  different one), and your message — the first 6,000 characters of it.
- Messages shorter than 15 characters are named from their words.
- Its answer is made safe exactly like your words are: lowercase letters, digits and dashes, at
  most four words and 32 characters. An answer that is a sentence rather than a name is ignored.
- **What it is told** to do with all that — a subject, not the first words; two to four words —
  is editable: **Settings → Assist → Naming instructions**. Write your own (always name the
  component, say) and **Restore built-in** goes back to Yardsort's. The rules above apply
  whatever the instructions say: four words, no `feature/`-style prefix, no spaces. See
  [Assist](assist.md#writing-commit-messages-pull-requests-and-workflows).

**On Start**, if the model has not yet answered for the message as it now stands, Yardsort waits
for it: the button says **Naming…**, and **Start without waiting** beside the field goes ahead
with your words instead. An agent gets 45 seconds. If it fails or gives no name, the workspace is
named from your words, and hovering _from your words_ says why.

**Your own name wins.** Type in the field and nothing replaces what you typed; **Use suggestion**
goes back to the suggested one. Clear the field and the suggestion it then shows faintly is
the one used.

Names are chosen when the workspace is created; later messages do not rename it, and **Rename…**
later changes only the label in the sidebar (see [below](#rename)).

If preparation or the agent launch fails, the worktree and its branch are kept, so script output
and copied files remain available. The error names its folder. Fix the problem and open the
workspace to start an agent, or delete it through the workspace menu if it is no longer needed.

### From a pull request

**Start workspace** on a pull request in the [Pull requests](pull-requests.md) view opens this
same composer with the pull request's branch already chosen under **Open existing branch**. The
agent, the message and **Start** are yours as usual, and nothing is created until you press it.
The line under the box says when the branch comes from a fork — Yardsort will not push it — and
when a branch you already had is behind the pull request. See
[Start a workspace from a pull request](pull-requests.md#start-a-workspace-from-a-pull-request).

### From a task

**Delegate** on a task in the [Tasks](tasks.md) view opens this same composer with the message
written from the task — its title, description and latest comments, marked as text other people
wrote. A line above the box says which task, and to read the message before you start. The
workspace is named after the task rather than the message, and remembers it: its row shows the
task's key until it has a pull request. See
[Handing a task to an agent](tasks.md#handing-a-task-to-an-agent).

### Where the folders go

`~/yardsort/<project>/<workspace>` by default. Change the folder and the `ys/` branch prefix in
[Settings → Workspaces](settings.md#workspaces). Changing them affects new workspaces only.

### Files git does not track

A fresh worktree contains what is committed — so `.env` files, `node_modules` and other ignored
or untracked things are **not** there by default. Configure **Files to copy** and a setup command
in [Project settings](projects.md#project-automation) to prepare each new or restored worktree
automatically, or install dependencies and copy files yourself in a shell tab.

## Worktrees made elsewhere

Not every worktree of a repository is a workspace. Yardsort shows the ones it made, and picks up
on its own only worktrees under its own folder (`~/yardsort` by default, see
[Settings → Workspaces](settings.md#workspaces)) — which is how a project's workspaces come back
when the project is removed and added again. A worktree anywhere else — made by hand, by another
tool, or by a script — is left alone until you ask for it.

To bring those in, choose **Import worktrees…** from the [project menu](projects.md#the-project-menu)
or from the composer. The dialog lists every worktree git knows about that is not a workspace,
with its branch and its path, all ticked; untick what you do not want and press **Import**.
Nothing is moved or changed: the folder stays where it is, on the branch it has, and Yardsort just
learns about it. An imported workspace is named after its folder; rename it if you like.

To go the other way, **Forget…** in the workspace menu takes a workspace out of Yardsort without
touching its folder or its branch.

## Workspaces on your other computers

In a project that [syncs](remote.md#syncing-projects) with your other computers, their workspaces
of it are listed under the project, folded into **on other computers (n)** below the archived ones:
name, computer, branch and task. None of them is a workspace here, and nothing is made for one by
itself: no worktree, no branch, no folder. Your own workspaces are listed on those computers the
same way, renamed, archived or gone as you rename, archive or delete them here, and forgetting one
takes it off their lists.

**Check out here**, on one of them, makes it a workspace here too, of this computer's own. Push its
branch from the other computer first: Yardsort fetches it from the project's remote (`origin`, or
the only one), never from the server, which has no commits. A branch of that name here is used if it
has nothing the remote's has not, and moved up to the remote's when it is behind; one with commits of
its own is left exactly as it is, and checking out is refused until you bring the two together with
Git. Refused too: a branch already checked out here, or a workspace here on it already. The other
computer's workspace stays as it is, and listed as its own.

## The workspace menu

Hover a workspace and press **⋯**, or right-click it.

### Run workflow… and Request code review…

Start a [workflow](workflows.md) in this workspace: **Run workflow…** asks which, **Request code
review…** goes straight to the built-in review. Both open the same dialog, which asks the
workflow's inputs and shows the pull request it will use. The `local` workspace has them too,
from its right-click menu.

### Track pull request…

Follow a pull request in another repository with this workspace — one an agent opened in a nested
clone inside the project's folder. Paste its link and press **Track**; its number and checks then
show on the row as **lib#7**. See
[Pull requests in other repositories](commits-and-pull-requests.md#pull-requests-in-other-repositories).

### Run smoke test…

Run one of the worktree's [smoke tests](smoke-tests.md#run-smoke-test) here: the dialog lists
them with their readiness, asks the chosen test's inputs, and shows its steps in words before
**Run**, which is also the approval a new or changed file needs. The run opens as a tab beside
the terminals. The dialog lists the workspace's recent runs too, to open any again.

### Triggers…

Opens the [Triggers](triggers.md) view on this workspace's triggers, where **New trigger…** makes
one that starts here: a workflow or a smoke test that starts when the agent says it is done, a
review comes in, the checks fail.

### Fork into new workspace…

Start new work from where this workspace stands, without sharing its folder: a new workspace, on
a new branch made from this one's, in its own worktree. It is for the moment you are partway
through a feature and want the next one to build on it — where a
[handoff](terminals-and-sessions.md#handing-work-to-another-agent) would put the next agent in the
same worktree, on the same branch.

It opens the [composer](#starting-one-the-composer), headed _Fork … into a new workspace_, with
**Branch** already on this workspace's branch. The message starts empty: say what to do next.
Your message is the new workspace's task, and names it. After it, the agent gets what Yardsort
recorded about the workspace you forked — the same record a handoff is written from, worded for
a new branch: what that workspace was asked, its commits (now in your history), its changed
files, what its agents did, and the project's memory when the project shares it. **Show what goes
with it** reads that part; it is not edited there.

A fork starts from the **commits**. Files changed and not committed stay in the workspace you
forked, and the composer says how many: commit them there first to bring them along. The new
branch's base is the branch you forked from, so its Changes list and its pull request are
measured against that branch, not the project's default. The workspace you forked is left as it
is, and its agents carry on.

The record goes only with a branch started from the one you forked, since only then are its
commits there. Pick anything else under **Branch** — or fork a workspace whose branch has gone
since — and the composer says so in amber: it starts an ordinary new workspace, with nothing of
the forked one's record and the project's memory offered as usual.

From a terminal, `ys workspace fork <workspace> "<prompt>"` does the same, and `--print` shows the
message without making anything — see the [CLI guide](cli.md#ys-workspace-fork-workspace-prompt).

The item is greyed out for a workspace that is not on a branch (a detached checkout, or a branch
with no commits yet). The `local` workspace has it too, when its checkout is on a branch.

### Rename…

Changes the **label only**. The folder and the branch keep their names on purpose: agents file
their conversations by folder, so moving it would orphan them — and would pull the rug from under
anything running there.

### Archive…

For work you are done with _for now_. The folder is removed from disk; the **branch, its commits
and the session history are kept**. The workspace moves to a collapsed **archived (n)** group at
the bottom of its project.

**Restore workspace**, from the archived entry's menu, checks the branch out again _at the same
path_ — which is what makes its old conversations resumable.

### Forget…

For a worktree that is not Yardsort's to remove — one you imported, or one another tool owns.
The workspace leaves the list and **nothing on disk is touched**: the folder and the branch stay
exactly as they are. Terminals running in it are closed.

Its saved conversations are kept by default, so if the worktree is ever imported again they are
back with it. Tick **Also delete its saved conversations** in the dialog to drop them instead.

### Delete workspace…

Removes the folder and forgets the workspace. **The branch is always kept** — deleting a workspace
never throws away commits. Delete the branch yourself with git if you want it gone. The
workspace's [triggers](triggers.md) go with it, with their history; its schedules stay, waiting
for another workspace.

`ys workspace delete <name>` does the same thing from a terminal, which is how a harness can
remove a workspace it is finished with. See [the command line](cli.md#ys-workspace-delete-workspace).

### How did it go?

After an archive or a delete, the bottom of the sidebar asks how the attempt went: **Kept**,
**Partly** or **Discarded**. One optional click; **×** leaves it for later. Deleting keeps the
attempt's record, so it can be judged afterwards in **Outcomes…** — see [Outcomes](outcomes.md).

### Uncommitted work is protected

Archiving and deleting both remove a folder, and uncommitted changes live only there. If there
are any, Yardsort stops and asks again, saying plainly that the work will be lost for good.
Nothing is destroyed on the first click. On the command line the same refusal is the default:
`ys workspace delete` removes nothing until `--force` is passed.

## When a workspace's folder disappears

If the folder is deleted behind Yardsort's back, the workspace is marked **missing**. Its menu
offers **Restore from its branch** (check it out again in the same place) or **Delete**.

### When the branch goes too

Removing a worktree _and_ its branch with git — `git worktree remove` followed by `git branch -D`,
say — leaves a workspace with nothing behind it: no folder to open, no branch to restore from. It
is marked **gone**, and its menu offers only **Rename…** and **Delete workspace…**.

Yardsort notices this the next time it reads the project — at startup, and whenever its window
comes back into focus — and asks whether to delete the workspace from the app as well. Saying
**Delete workspace** forgets the workspace and its session history; nothing on disk is touched,
because there is nothing left there. Saying **Keep** leaves the entry alone and is remembered, so
you are not asked about the same workspace twice.

## Workspace previews

Hover or keyboard-focus a workspace row for its name, branch and pull request details, and the
[task it was started from](tasks.md#handing-a-task-to-an-agent) when there is one. The PR
preview includes review status, line counts and expandable checks; see
[Commits & pull requests](commits-and-pull-requests.md).

The harness pill counts open harness tabs, including finished tabs whose output is still open;
shell tabs are excluded. Hover or focus the pill to see each harness and whether it is working,
waiting, finished or failed. Select a harness in the preview to open that workspace and its
existing terminal. Escape dismisses the preview; Arrow Down from the focused pill enters it.
