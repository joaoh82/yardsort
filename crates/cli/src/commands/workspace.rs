//! `ys workspace …`

use std::path::{Component, Path, PathBuf};

use pty_host::TermSize;
use serde::Serialize;
use yardsort_core::activity::digest;
use yardsort_core::git::normalize;
use yardsort_core::launch::{HarnessRequest, Launch, Launcher};
use yardsort_core::store::WorkspaceRow;
use yardsort_core::tasks::delegate::{self, TaskRef};
use yardsort_core::usage::logs::Sources;
use yardsort_core::workspaces::Workspaces;

use crate::{table, Failure, Output, Yardsort};

/// A workspace started here has no window attached, so the size is only what the program is told
/// on its first draw. Wide enough that an agent's own formatting is not wrapped oddly before
/// anybody attaches; the app resizes it the moment somebody opens the tab.
pub(crate) const DETACHED_SIZE: TermSize = TermSize {
    cols: 120,
    rows: 30,
};

#[derive(clap::Subcommand)]
pub enum Command {
    /// List workspaces.
    List {
        /// Only this project's, by name or id.
        #[arg(long, value_name = "PROJECT")]
        project: Option<String>,
        /// Include archived ones.
        #[arg(long)]
        all: bool,
    },
    /// Create a workspace — a branch and a worktree — and start an agent in it.
    New {
        /// The project to branch from, by name or id.
        project: String,
        /// The first message for the agent. Also names the branch.
        ///
        /// A message is free text, so it may start with `-` — a bullet pasted out of a list is
        /// the usual way — and must not be read as an option.
        #[arg(allow_hyphen_values = true)]
        prompt: String,
        /// Branch to start from. Defaults to the repository's default branch.
        #[arg(long, value_name = "BRANCH")]
        base: Option<String>,
        /// Which harness to run. Defaults to the first one installed.
        #[arg(long, value_name = "ID")]
        harness: Option<String>,
        /// Model for the harness, if it takes one.
        #[arg(long, value_name = "MODEL")]
        model: Option<String>,
        /// Effort or thinking level, if the harness takes one.
        #[arg(long, value_name = "LEVEL")]
        effort: Option<String>,
        /// Only create the branch and worktree; start nothing.
        #[arg(long)]
        no_agent: bool,
    },
    /// Print the handoff packet for a workspace, as the next agent's first message.
    ///
    /// What Yardsort recorded there — the task, where the branch stands, what each agent run
    /// did, what is not known. The same text the app's Hand off… button starts from, without
    /// Assist's ranking, which the command line has no key for.
    Handoff {
        /// The workspace, by name or id.
        workspace: String,
    },
    /// Fork a workspace: a new workspace on a new branch made from its branch, with an agent told
    /// what was done there.
    ///
    /// For building the next thing on work in progress without sharing its folder. The new
    /// branch starts from the workspace's commits; its uncommitted files stay where they are.
    /// The message is the new workspace's task and names it; the agent gets the workspace's
    /// handoff record after it, worded for a fork, as the app's Fork into new workspace… sends.
    Fork {
        /// The workspace to fork, by name or id.
        workspace: String,
        /// What to do next: the agent's first message, and the new workspace's name.
        ///
        /// Free text, so it may start with `-`.
        #[arg(allow_hyphen_values = true)]
        prompt: String,
        /// Which harness to run. Defaults to the first one installed.
        #[arg(long, value_name = "ID")]
        harness: Option<String>,
        /// Model for the harness, if it takes one.
        #[arg(long, value_name = "MODEL")]
        model: Option<String>,
        /// Effort or thinking level, if the harness takes one.
        #[arg(long, value_name = "LEVEL")]
        effort: Option<String>,
        /// Only create the branch and worktree; start nothing, and send nothing.
        #[arg(long)]
        no_agent: bool,
        /// Write the message an agent would be given, and stop: nothing is created or started.
        #[arg(long, conflicts_with = "no_agent")]
        print: bool,
    },
    /// What was said in the workspace's other conversations, for an agent joining the work.
    ///
    /// Every message the user typed and each turn's last reply, newest first, read from the
    /// agents' own transcripts — tool calls, their output and the agents' reasoning left out —
    /// within a budget. Only while the project shares its conversations, which is off until the
    /// user turns it on in Yardsort. Run by an agent, its own conversation is left out.
    Context {
        /// The workspace, by name or id. Default: the one this is run in.
        workspace: Option<String>,
        /// Only this conversation, by the id the digest shows (or the start of it).
        #[arg(long, value_name = "ID")]
        conversation: Option<String>,
        /// Show this turn whole — everything the agent wrote in it — still without tool output.
        #[arg(long, value_name = "N")]
        turn: Option<usize>,
        /// Only turns from this time on, in UTC: `2026-10-25T13:00Z`.
        #[arg(long, value_name = "TIME")]
        since: Option<String>,
        /// How many characters the digest may hold, across every conversation.
        #[arg(long, value_name = "CHARS", default_value_t = digest::DEFAULT_BUDGET)]
        budget: usize,
    },
    /// Say the work in this workspace is committed and ready to be looked at.
    ///
    /// For an agent to run when its task is done. A trigger listening for it — a review when
    /// the work is done, say — starts what it starts. Run it once the work is done, not to
    /// pause or to ask a question.
    Done {
        /// The workspace, by name or id. Default: the one this is run in.
        #[arg(long, value_name = "WORKSPACE")]
        workspace: Option<String>,
        /// Anything the next one should know, in a sentence or two.
        #[arg(long)]
        note: Option<String>,
    },
    /// Remove a workspace's folder and forget it. The branch, and its commits, are kept.
    ///
    /// Uncommitted changes and untracked files are refused unless `--force` is given: they live
    /// only in the folder this removes, so there is no way back to them.
    Delete {
        /// Which one: a workspace name, or its id from `ys workspace list --json`.
        workspace: String,
        /// Delete even when the folder holds work that is not committed.
        ///
        /// That work cannot be recovered. The branch is still kept.
        #[arg(long)]
        force: bool,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Workspace {
    id: String,
    name: String,
    project: String,
    /// `local` is the project's own checkout, which every project has and nobody created;
    /// `worktree` is one Yardsort made. Scripts want to tell them apart.
    kind: String,
    branch: Option<String>,
    path: String,
    archived: bool,
    /// The tasks it was started from, oldest first: see `ys task start`.
    tasks: Vec<TaskRef>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Created {
    id: String,
    name: String,
    branch: Option<String>,
    path: String,
    /// The PTY session running the agent, when one was started.
    session: Option<String>,
    harness: Option<String>,
    /// The task it was started from, when it was: its key, `#91`.
    #[serde(skip_serializing_if = "Option::is_none")]
    task: Option<String>,
    /// The workspace it was forked from, when it was, by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    forked_from: Option<String>,
    /// Files changed and not committed in the forked workspace, which did not come along.
    #[serde(skip_serializing_if = "Option::is_none")]
    left_uncommitted: Option<usize>,
}

pub fn run(ys: &Yardsort, command: Command, out: &Output) -> Result<(), Failure> {
    match command {
        Command::List { project, all } => list(ys, project, all, out),
        Command::New {
            project,
            prompt,
            base,
            harness,
            model,
            effort,
            no_agent,
        } => new(
            ys, project, prompt, None, None, base, harness, model, effort, no_agent, out,
        ),
        Command::Fork {
            workspace,
            prompt,
            harness,
            model,
            effort,
            no_agent,
            print,
        } => fork(
            ys, &workspace, prompt, harness, model, effort, no_agent, print, out,
        ),
        Command::Delete { workspace, force } => delete(ys, &workspace, force, out),
        Command::Done { workspace, note } => done(ys, workspace.as_deref(), note, out),
        Command::Handoff { workspace } => handoff(ys, &workspace, out),
        Command::Context {
            workspace,
            conversation,
            turn,
            since,
            budget,
        } => context(
            ys,
            workspace.as_deref(),
            conversation,
            turn,
            since.as_deref(),
            budget,
            out,
        ),
    }
}

/// What `done` said.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Said {
    workspace: String,
    workspace_id: String,
    head: Option<String>,
    note: Option<String>,
    /// Whether an enabled trigger there listens for it.
    heard: bool,
}

fn done(
    ys: &Yardsort,
    workspace: Option<&str>,
    note: Option<String>,
    out: &Output,
) -> Result<(), Failure> {
    let workspace = match workspace {
        Some(wanted) => find_workspace(ys, wanted)?,
        None => super::workflow::here(ys)?,
    };
    // From an agent's terminal, the launch environment says which conversation said it.
    let record = std::env::var(yardsort_core::activity::RECORD_ENV)
        .ok()
        .filter(|v| !v.is_empty())
        .filter(|record| {
            ys.store
                .session(record)
                .ok()
                .flatten()
                .is_some_and(|session| session.workspace_id == workspace.id)
        });
    let head = ys.git().ok().and_then(|git| {
        git.commit_id(Path::new(&workspace.path), "HEAD")
            .ok()
            .flatten()
    });
    let note = note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
    ys.store.add_done_signal(
        &workspace.id,
        record.as_deref(),
        head.as_deref(),
        note.as_deref(),
    )?;
    let heard = yardsort_core::trigger::listens_for(
        &ys.store,
        &workspace.id,
        yardsort_core::trigger::TriggerEvent::WorkspaceDone,
    )?;
    let said = Said {
        workspace: workspace.name.clone(),
        workspace_id: workspace.id.clone(),
        head,
        note,
        heard,
    };
    out.emit(&said, || {
        sayln!("Noted: the work in {} is done.", workspace.name);
        if !heard {
            sayln!(
                "No trigger in {} listens for it, so nothing starts.",
                workspace.name
            );
        } else if !yardsort_core::presence::app_running(&ys.data_dir) {
            sayln!("Yardsort is not running. What listens for it starts when it opens.");
        }
    })
}

/// One turn, whole, as `--json` gives it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WholeTurn {
    conversation: String,
    harness: String,
    n: usize,
    at: i64,
    user: String,
    said: Vec<String>,
}

fn context(
    ys: &Yardsort,
    wanted: Option<&str>,
    conversation: Option<String>,
    turn: Option<usize>,
    since: Option<&str>,
    budget: usize,
    out: &Output,
) -> Result<(), Failure> {
    let since = since.map(parse_since).transpose()?;
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let workspace = match wanted {
        Some(wanted) => find_workspace(ys, wanted)?,
        None => {
            let cwd = std::env::current_dir().map_err(|e| Failure::new(format!("cwd: {e}")))?;
            let located = yardsort_core::memory::locate(
                &ys.store,
                env(yardsort_core::activity::RUN_ENV).as_deref(),
                env(yardsort_core::activity::WORKSPACE_ENV).as_deref(),
                &cwd,
            )?;
            let id = located
                .and_then(|(_, source)| source.workspace_id)
                .ok_or_else(|| {
                    Failure::new("Not inside a Yardsort workspace. Run this in one, or name it.")
                })?;
            find_workspace(ys, &id)?
        }
    };
    // Reading the digest is giving it to whoever runs this, most often an agent: it follows the
    // project's switch, as `ys memory list` does.
    if !ys.store.conversations_shared(&workspace.project_id)? {
        return Err(Failure::new(
            "This project does not share its agents' conversations with each other. The user \
             can turn that on in Yardsort (Memory… in the project's menu).",
        ));
    }
    ys.drain_spool();
    let sources = Sources::from_env(&|name| env(name).or_else(|| ys.env().vars.get(name).cloned()));
    let asking = env(yardsort_core::activity::RECORD_ENV);
    let conversations =
        digest::gather(&ys.store, &workspace, asking.as_deref(), &sources, now_ms())?;
    if let Some(n) = turn {
        let matching: Vec<_> = conversations
            .iter()
            .filter(|c| conversation.as_deref().is_none_or(|p| c.id.starts_with(p)))
            .collect();
        let c = match matching.as_slice() {
            [one] => *one,
            [] => return Err(Failure::new("No other conversation here has that id.")),
            _ => {
                return Err(Failure::new(
                    "There is more than one conversation here: name one with --conversation.",
                ))
            }
        };
        let text = digest::render_whole_turn(c, n).ok_or_else(|| {
            Failure::new(format!(
                "Conversation {} has {} turns; there is no turn {n}.",
                yardsort_core::memory::short_id(&c.id),
                c.turns.len()
            ))
        })?;
        let whole = &c.turns[n - 1];
        let json = WholeTurn {
            conversation: yardsort_core::memory::short_id(&c.id).to_owned(),
            harness: c.harness.clone(),
            n,
            at: whole.at,
            user: whole.user.clone(),
            said: whole.said.clone(),
        };
        return out.emit(&json, || say!("{text}"));
    }
    let shown = digest::select(
        &conversations,
        &digest::Options {
            budget,
            conversation,
            since,
        },
    );
    out.emit(&shown, || say!("{}", digest::render(&shown)))
}

/// A UTC time as people write it: `2026-10-25T13:00Z`, with seconds or without.
fn parse_since(text: &str) -> Result<i64, Failure> {
    let refused = || {
        Failure::new(format!(
            "--since takes a time in UTC, like 2026-10-25T13:00Z; {text:?} is not one."
        ))
    };
    let body = text.strip_suffix('Z').ok_or_else(refused)?;
    let (_, clock) = body.split_once('T').ok_or_else(refused)?;
    let full = if clock.matches(':').count() == 1 {
        format!("{body}:00Z")
    } else {
        format!("{body}Z")
    };
    yardsort_core::activity::iso_to_ms(&full).ok_or_else(refused)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// The packet, as text or, with `--json`, as `{ text, runs, events }`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Packet {
    text: String,
    runs: usize,
    events: usize,
}

fn handoff(ys: &Yardsort, wanted: &str, out: &Output) -> Result<(), Failure> {
    let (_, facts) = packet_facts(ys, wanted)?;
    let packet = Packet {
        runs: facts.runs.len(),
        events: facts.events,
        text: yardsort_core::activity::handoff::render(&facts),
    };
    out.emit(&packet, || say!("{}", packet.text))
}

/// What a fork carries from the workspace it was made from.
pub(super) struct Forked {
    from: String,
    packet: String,
    uncommitted: usize,
}

/// `--print`: the message the agent would be given, as text or as `{ text, branch, uncommitted }`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ForkMessage {
    text: String,
    branch: String,
    uncommitted: usize,
}

#[allow(clippy::too_many_arguments)]
fn fork(
    ys: &Yardsort,
    wanted: &str,
    prompt: String,
    harness: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    no_agent: bool,
    print: bool,
    out: &Output,
) -> Result<(), Failure> {
    let (workspace, facts) = packet_facts(ys, wanted)?;
    let branch = facts.branch.clone().ok_or_else(|| {
        Failure::new(format!(
            "{} is not on a branch, so there is nothing to fork from.",
            workspace.name
        ))
    })?;
    let packet = yardsort_core::activity::handoff::render_for(
        &facts,
        yardsort_core::activity::handoff::Purpose::Fork,
    );
    if print {
        // As the launcher joins them: the message, then the packet in the memory's place.
        let message = ForkMessage {
            text: match prompt.trim() {
                "" => packet,
                prompt => format!("{prompt}\n\n{packet}"),
            },
            branch,
            uncommitted: facts.uncommitted.len(),
        };
        return out.emit(&message, || say!("{}", message.text));
    }
    new(
        ys,
        workspace.project_id.clone(),
        prompt,
        None,
        Some(Forked {
            from: workspace.name.clone(),
            packet,
            uncommitted: facts.uncommitted.len(),
        }),
        Some(branch),
        harness,
        model,
        effort,
        no_agent,
        out,
    )
}

/// A workspace and everything its handoff packet is written from — the store's half, git's,
/// and what was said in its conversations when the project shares them.
fn packet_facts(
    ys: &Yardsort,
    wanted: &str,
) -> Result<(WorkspaceRow, yardsort_core::activity::handoff::Facts), Failure> {
    ys.drain_spool();
    let workspace = find_workspace(ys, wanted)?;
    let root = PathBuf::from(&workspace.path);
    if !root.is_dir() {
        return Err(Failure::new(format!(
            "{} does not exist any more.",
            workspace.path
        )));
    }
    let git = ys.git()?;
    let mut facts = yardsort_core::activity::handoff::facts(
        &ys.store,
        &git,
        &root,
        &workspace.id,
        workspace.base_branch.as_deref(),
    )?;
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let sources = Sources::from_env(&|name| env(name).or_else(|| ys.env().vars.get(name).cloned()));
    facts.said = digest::packet_section(&ys.store, &workspace, &sources, now_ms())?;
    Ok((workspace, facts))
}

fn list(ys: &Yardsort, project: Option<String>, all: bool, out: &Output) -> Result<(), Failure> {
    let only = project.map(|p| ys.project(&p)).transpose()?;
    let projects = ys.store.projects()?;
    let named = |id: &str| {
        projects
            .iter()
            .find(|p| p.id == id)
            .map_or("?", |p| p.name.as_str())
            .to_owned()
    };
    let workspaces: Vec<Workspace> = ys
        .store
        .workspaces()?
        .into_iter()
        .filter(|w| only.as_ref().is_none_or(|p| w.project_id == p.id))
        .filter(|w| all || !w.archived)
        .map(|w| Workspace {
            project: named(&w.project_id),
            tasks: ys
                .store
                .workspace_tasks(&w.id)
                .unwrap_or_default()
                .into_iter()
                .filter_map(TaskRef::from_row)
                .collect(),
            id: w.id,
            name: w.name,
            kind: w.kind,
            branch: w.branch,
            path: w.path,
            archived: w.archived,
        })
        .collect();

    out.emit(&workspaces, || {
        if workspaces.is_empty() {
            sayln!("No workspaces.");
            return;
        }
        let mut rows = vec![vec![
            "PROJECT".to_owned(),
            "NAME".to_owned(),
            "BRANCH".to_owned(),
            "PATH".to_owned(),
        ]];
        rows.extend(workspaces.iter().map(|w| {
            vec![
                w.project.clone(),
                if w.archived {
                    format!("{} (archived)", w.name)
                } else {
                    w.name.clone()
                },
                // `local` is whatever branch you happen to have out there, which this does not
                // ask git for; the app's bottom bar is where that is shown.
                w.branch.clone().unwrap_or_else(|| "—".to_owned()),
                w.path.clone(),
            ]
        }));
        table(&rows);
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn new(
    ys: &Yardsort,
    project: String,
    prompt: String,
    // The task this is started from: it names the workspace and is recorded against it.
    task: Option<TaskRef>,
    // The workspace this is forked from: its packet goes to the agent after the message.
    forked: Option<Forked>,
    base: Option<String>,
    harness: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    no_agent: bool,
    out: &Output,
) -> Result<(), Failure> {
    let project = ys.project(&project)?;
    // Pick the harness before making anything: a typo in `--harness` should not leave a branch
    // and a worktree behind.
    let harness = if no_agent {
        None
    } else {
        Some(choose_harness(ys, harness.as_deref())?)
    };

    let git = ys.git()?;
    let worktree_root = ys.worktree_root()?;
    let workspaces = Workspaces {
        env: ys.env(),
        store: &ys.store,
        git: &git,
        worktree_root: &worktree_root,
        settings: &ys.settings.workspaces,
    };
    let workspace: WorkspaceRow = match &task {
        Some(task) => {
            let name = delegate::workspace_name(task);
            let row = workspaces.create_named(&project.id, base.as_deref(), &name)?;
            ys.store.link_task(&row.id, &task.row())?;
            row
        }
        None => workspaces.create(&project.id, base.as_deref(), &prompt)?,
    };

    let mut created = Created {
        id: workspace.id.clone(),
        name: workspace.name.clone(),
        branch: workspace.branch.clone(),
        path: workspace.path.clone(),
        session: None,
        harness: harness.clone(),
        task: task.as_ref().map(|task| task.key.clone()),
        forked_from: forked.as_ref().map(|forked| forked.from.clone()),
        left_uncommitted: forked.as_ref().map(|forked| forked.uncommitted),
    };

    if let Some(harness) = harness {
        let connected = ys.daemon_or_start();
        if !connected.status.running {
            // Without a daemon the agent would belong to this process and die when it returns,
            // which is the opposite of what this command is for.
            return Err(Failure::new(format!(
                "The workspace is ready at {}, but no terminal daemon could be started, so an \
                 agent would stop the moment this command returned.{}\nStart the agent from the \
                 app, or see {}.",
                workspace.path,
                connected
                    .status
                    .problem
                    .map(|p| format!("\n  {p}"))
                    .unwrap_or_default(),
                connected.status.log_path,
            )));
        }
        let session = Launcher {
            store: &ys.store,
            host: connected.host.as_ref(),
            env: ys.env(),
            harnesses: &ys.settings.harnesses,
            instructions: &ys.settings.instructions,
            activity: &ys.settings.activity,
            launched_by: yardsort_core::activity::LaunchedBy::Cli,
            data_dir: &ys.data_dir,
        }
        .in_workspace(
            &workspace.id,
            Launch::Harness(HarnessRequest {
                id: harness,
                model,
                effort,
                prompt: Some(prompt),
                handoff: false,
                skip_memory: false,
                quiet_memory: false,
                skip_context: false,
                fork_packet: forked.map(|forked| forked.packet),
            }),
            DETACHED_SIZE,
        )?;
        created.session = Some(session.id.0.clone());
    }

    out.emit(&created, || {
        sayln!("created  {}", created.name);
        if let Some(task) = &created.task {
            sayln!("  task   {task}");
        }
        if let Some(from) = &created.forked_from {
            sayln!("  from   {from}");
        }
        if let Some(branch) = &created.branch {
            sayln!("  branch {branch}");
        }
        sayln!("  path   {}", created.path);
        match (&created.harness, &created.session) {
            (Some(harness), Some(session)) => {
                sayln!("  agent  {harness} ({})", short(session));
                sayln!("\nIt keeps working after this command returns. Open Yardsort to watch.");
            }
            _ => sayln!("\nNothing started. Open it in Yardsort to start an agent."),
        }
        if let (Some(from), Some(left @ 1..)) = (&created.forked_from, created.left_uncommitted) {
            sayln!(
                "\n{} uncommitted in {from} stayed there: a fork starts from the commits.",
                if left == 1 {
                    "1 file".to_owned()
                } else {
                    format!("{left} files")
                }
            );
        }
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Deleted {
    id: String,
    name: String,
    project: String,
    /// Kept on purpose. Commits are never thrown away by deleting a workspace.
    branch: Option<String>,
    path: String,
}

/// Remove the worktree and the record. A running process is left running: a harness deletes the
/// workspace it is standing in by calling this, and has to be able to finish afterwards.
fn delete(ys: &Yardsort, wanted: &str, force: bool, out: &Output) -> Result<(), Failure> {
    let workspace = find_workspace(ys, wanted)?;
    if workspace.kind != "worktree" {
        return Err(Failure::new(
            "The local workspace is the project's own checkout and cannot be deleted.".to_owned(),
        ));
    }

    let path = PathBuf::from(&workspace.path);
    // Windows refuses to delete a directory that is some process's current directory, and git
    // deletes the contents before that refusal — so a failure would still have destroyed the
    // folder. Step out first, and on Windows make sure nobody else is holding it either.
    step_out_of(&path)?;
    ensure_folder_can_be_removed(&path)?;

    let git = ys.git()?;
    let worktree_root = ys.worktree_root()?;
    let result = Workspaces {
        env: ys.env(),
        store: &ys.store,
        git: &git,
        worktree_root: &worktree_root,
        settings: &ys.settings.workspaces,
    }
    .delete(&workspace.id, force);

    if let Err(error) = result {
        if error.code == "worktree_dirty" {
            return Err(Failure::new(format!(
                "{} has uncommitted changes or untracked files, so it was not deleted.\n\
                 Pass --force to delete it anyway. That work is in no commit and cannot be \
                 recovered.\n\
                 The branch is kept either way.",
                workspace.name
            )));
        }
        return Err(error.into());
    }

    let projects = ys.store.projects()?;
    let project = projects
        .iter()
        .find(|p| p.id == workspace.project_id)
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "?".to_owned());
    let deleted = Deleted {
        id: workspace.id,
        name: workspace.name,
        project,
        branch: workspace.branch,
        path: workspace.path,
    };
    out.emit(&deleted, || {
        sayln!("deleted  {}", deleted.name);
        if let Some(branch) = &deleted.branch {
            sayln!("  branch {branch} (kept)");
        }
        sayln!("  path   {}", deleted.path);
    })
}

/// Leave `workspace` when this process is standing in it. Otherwise removing the folder fails on
/// Windows, because a current directory cannot be deleted there.
fn step_out_of(workspace: &Path) -> Result<(), Failure> {
    let Ok(cwd) = std::env::current_dir() else {
        return Ok(());
    };
    if !is_within(&cwd, workspace) {
        return Ok(());
    }
    std::env::set_current_dir(std::env::temp_dir()).map_err(|error| {
        Failure::new(format!(
            "Cannot leave {} in order to remove it: {error}",
            workspace.display()
        ))
    })
}

/// On Windows, prove the folder can be renamed aside and straight back. A program that still has
/// it as its current directory — the shell or agent that launched `ys` — makes the rename fail,
/// and then nothing has been deleted. Other platforms can remove a current directory outright.
fn ensure_folder_can_be_removed(path: &Path) -> Result<(), Failure> {
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(())
    }
    #[cfg(windows)]
    {
        if !path.is_dir() {
            return Ok(());
        }
        let Some(aside) = aside_path(path) else {
            return Ok(());
        };
        if let Err(error) = std::fs::rename(path, &aside) {
            if is_in_use(&error) {
                return Err(Failure::new(format!(
                    "{} is still the current directory of another program, so Windows will not \
                     remove it. Nothing was deleted.\n\
                     Run the command from outside that folder.",
                    path.display()
                )));
            }
            // Not the lock this is looking for. Let git try, and report whatever it hits.
            return Ok(());
        }
        if let Err(error) = std::fs::rename(&aside, path) {
            return Err(Failure::new(format!(
                "Moved {} to {} and could not move it back: {error}",
                path.display(),
                aside.display()
            )));
        }
        Ok(())
    }
}

/// A sibling name that does not exist yet, so the probe never lands on a real workspace.
#[cfg(windows)]
fn aside_path(path: &Path) -> Option<PathBuf> {
    let parent = path.parent()?;
    let name = path.file_name()?.to_string_lossy();
    let mut candidate = parent.join(format!(".{name}.ys-removing"));
    let mut n = 2u32;
    while candidate.exists() {
        candidate = parent.join(format!(".{name}.ys-removing-{n}"));
        n += 1;
    }
    Some(candidate)
}

#[cfg(windows)]
fn is_in_use(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::PermissionDenied
        || matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

/// `path` is `root` or something inside it. Compared by components, so `demo-2` is not inside
/// `demo`, and on Windows the case of the path does not matter.
fn is_within(path: &Path, root: &Path) -> bool {
    let path = normalize(path);
    let root = normalize(root);
    let mut rest = path.components();
    for component in root.components() {
        match rest.next() {
            Some(next) if same_component(&next, &component) => {}
            _ => return false,
        }
    }
    true
}

fn same_component(left: &Component<'_>, right: &Component<'_>) -> bool {
    if cfg!(windows) {
        left.as_os_str().eq_ignore_ascii_case(right.as_os_str())
    } else {
        left == right
    }
}

/// A workspace by id, or by name when that is unambiguous. Archived ones are included: deleting
/// is how an archived workspace is removed for good.
pub(crate) fn find_workspace(ys: &Yardsort, wanted: &str) -> Result<WorkspaceRow, Failure> {
    let workspaces = ys.store.workspaces()?;
    if let Some(exact) = workspaces.iter().find(|w| w.id == wanted) {
        return Ok(exact.clone());
    }
    let matches: Vec<_> = workspaces
        .iter()
        .filter(|w| w.name.eq_ignore_ascii_case(wanted))
        .collect();
    match matches.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(Failure::new(format!(
            "No workspace called {wanted:?}.{}",
            known_workspaces(ys, &workspaces)?
        ))),
        many => {
            let projects = ys.store.projects()?;
            let named = |id: &str| {
                projects
                    .iter()
                    .find(|p| p.id == id)
                    .map_or("?", |p| p.name.as_str())
            };
            Err(Failure::new(format!(
                "{} workspaces are called {wanted:?}. Use the id instead: {}.",
                many.len(),
                many.iter()
                    .map(|w| format!("{} ({})", w.id, named(&w.project_id)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )))
        }
    }
}

fn known_workspaces(ys: &Yardsort, workspaces: &[WorkspaceRow]) -> Result<String, Failure> {
    if workspaces.is_empty() {
        return Ok(" There are no workspaces yet.".to_owned());
    }
    let projects = ys.store.projects()?;
    let named = |id: &str| {
        projects
            .iter()
            .find(|p| p.id == id)
            .map_or("?", |p| p.name.as_str())
    };
    Ok(format!(
        " Known: {}.",
        workspaces
            .iter()
            .map(|w| format!("{} ({})", w.name, named(&w.project_id)))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// The harness to run: the one asked for, or the first that is actually installed.
pub(crate) fn choose_harness(ys: &Yardsort, wanted: Option<&str>) -> Result<String, Failure> {
    let all = yardsort_core::harness::resolve_all(&ys.settings.harnesses);
    let cwd = std::env::current_dir().unwrap_or_default();
    let installed = |command: &str| ys.env().find_program(command, &cwd).is_some();

    if let Some(wanted) = wanted {
        let found = all
            .iter()
            .find(|r| r.def.id.eq_ignore_ascii_case(wanted))
            .ok_or_else(|| {
                Failure::new(format!(
                    "No harness called {wanted:?}. Configured: {}.",
                    all.iter()
                        .map(|r| r.def.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })?;
        if !installed(&found.def.command) {
            return Err(Failure::new(format!(
                "{} is configured but `{}` is not on your PATH.",
                found.def.id, found.def.command
            )));
        }
        return Ok(found.def.id.clone());
    }

    all.iter()
        .find(|r| installed(&r.def.command))
        .map(|r| r.def.id.clone())
        .ok_or_else(|| {
            Failure::new(
                "No agent was found on your PATH. Install one, or name it with --harness."
                    .to_owned(),
            )
        })
}

/// Session ids are uuids; the first characters are enough to tell them apart when reading.
pub fn short(id: &str) -> String {
    id.chars().take(8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_contains_itself_and_its_children_but_not_a_sibling() {
        let root = Path::new("/tmp/ys-delete-probe/demo");
        assert!(is_within(root, root));
        assert!(is_within(Path::new("/tmp/ys-delete-probe/demo/src"), root));
        assert!(!is_within(Path::new("/tmp/ys-delete-probe/demo-2"), root));
        assert!(!is_within(Path::new("/tmp/ys-delete-probe"), root));
    }
}
