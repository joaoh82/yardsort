//! Persistent app state in SQLite. Pure storage: no git, no filesystem, no policy.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

/// Applied in order; a database's `user_version` is how many it has had. Never edit a shipped
/// migration — add a new one.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_init.sql"),
    include_str!("../migrations/0002_unique_workspace_path.sql"),
    include_str!("../migrations/0003_sessions.sql"),
    include_str!("../migrations/0004_session_prompt.sql"),
    include_str!("../migrations/0005_forgotten_workspaces.sql"),
    include_str!("../migrations/0006_removed_projects.sql"),
    include_str!("../migrations/0007_project_automation.sql"),
    include_str!("../migrations/0008_workspace_preparation.sql"),
    include_str!("../migrations/0009_agent_runs_and_events.sql"),
    include_str!("../migrations/0010_project_memory.sql"),
    include_str!("../migrations/0011_workspace_outcomes.sql"),
    include_str!("../migrations/0012_workflow_runs.sql"),
    include_str!("../migrations/0013_workflow_run_context.sql"),
    include_str!("../migrations/0014_workspace_tasks.sql"),
    include_str!("../migrations/0015_outcome_began.sql"),
    include_str!("../migrations/0016_project_conversations.sql"),
    include_str!("../migrations/0017_session_began.sql"),
    include_str!("../migrations/0018_remote_host.sql"),
    include_str!("../migrations/0019_smoke_tests.sql"),
    include_str!("../migrations/0020_smoke_test_settings.sql"),
    include_str!("../migrations/0021_smoke_test_browser.sql"),
    include_str!("../migrations/0022_schedules.sql"),
    include_str!("../migrations/0023_triggers.sql"),
    include_str!("../migrations/0024_pr_watches.sql"),
    include_str!("../migrations/0025_custom_events.sql"),
    include_str!("../migrations/0026_remote_computer.sql"),
    include_str!("../migrations/0027_tracked_pull_requests.sql"),
    include_str!("../migrations/0028_tracked_pr_watches.sql"),
    include_str!("../migrations/0029_workflow_step_outcome.sql"),
    include_str!("../migrations/0030_workflow_artifacts.sql"),
    include_str!("../migrations/0031_workflow_approval_decisions.sql"),
    include_str!("../migrations/0032_workflow_human_waits.sql"),
    include_str!("../migrations/0033_workflow_attempts.sql"),
    include_str!("../migrations/0034_workflow_approval_history.sql"),
    include_str!("../migrations/0035_workflow_clarifications.sql"),
    include_str!("../migrations/0036_mobile_notices.sql"),
    include_str!("../migrations/0037_workflow_remote_decisions.sql"),
    include_str!("../migrations/0038_remote_grant_kind.sql"),
    include_str!("../migrations/0039_agent_notices.sql"),
    include_str!("../migrations/0040_workflow_run_pull_requests.sql"),
    include_str!("../migrations/0041_schedule_new_workspace.sql"),
    include_str!("../migrations/0042_session_label.sql"),
    include_str!("../migrations/0043_sync.sql"),
    include_str!("../migrations/0044_sync_notes.sql"),
    include_str!("../migrations/0045_sync_workspaces.sql"),
    include_str!("../migrations/0046_notifications.sql"),
    include_str!("../migrations/0047_remote_email.sql"),
    include_str!("../migrations/0048_triggers_go_with_their_workspace.sql"),
    include_str!("../migrations/0049_session_instructions.sql"),
    include_str!("../migrations/0050_one_sign_in.sql"),
    include_str!("../migrations/0051_waiting_messages.sql"),
];

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("cannot create the data directory: {0}")]
    Io(#[from] std::io::Error),
    #[error("this database was written by a newer version of Yardsort (schema {found}, this build knows {known})")]
    TooNew { found: usize, known: usize },
    /// A rule of the records, said in words for the person who hit it.
    #[error("{0}")]
    Refused(String),
}

pub type StoreResult<T> = Result<T, StoreError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRow {
    pub id: String,
    pub name: String,
    pub root_path: String,
}

/// This machine as a host on a Yardsort server. See `migrations/0018_remote_host.sql`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteHostRow {
    pub server_url: String,
    pub server_id: String,
    pub host_id: String,
    pub device_id: String,
    pub name: String,
    pub enabled_at: i64,
    /// Who it signed in as, as the identity provider said at that sign-in; `None` when it would
    /// not say, or for a sign-in from before this was kept.
    pub email: Option<String>,
}

/// Where a host is in the move to letting its account's devices in without asking
/// (docs/design/51-one-sign-in.md §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteOpened {
    /// Signed in before there was such a thing, and still to be moved.
    SignedInBefore,
    /// Moved, and its person has not been told.
    ToTell,
    /// Nothing to do or to say.
    Settled,
}

/// This machine as a client of other hosts. See `migrations/0026_remote_computer.sql`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteComputerRow {
    pub server_url: String,
    pub server_id: String,
    pub device_id: String,
    pub name: String,
    pub signed_in_at: i64,
    /// Who it signed in as, as for [`RemoteHostRow::email`].
    pub email: Option<String>,
}

/// A device this host's person let in. `scopes` and `projects` are JSON, as on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteGrantRow {
    pub id: String,
    pub device_id: String,
    pub device_name: String,
    pub scopes: String,
    pub projects: String,
    pub approved_at: i64,
    /// `phone`, `computer`, `host`, or `other`, when this pairing recorded one.
    pub device_kind: Option<String>,
}

/// A pull request in another repository that a workspace follows. See
/// `migrations/0023_tracked_pull_requests.sql`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackedPullRequestRow {
    pub id: String,
    pub workspace_id: String,
    /// The conversation that opened it, when that is known.
    pub session_id: Option<String>,
    /// `host/owner/name`.
    pub repo: String,
    pub number: u32,
    pub url: String,
    /// `app`, `cli` or `hook`.
    pub tracked_by: String,
    pub created_at: i64,
}

/// What [`Store::track_pull_request`] is given.
#[derive(Debug, Clone, Copy)]
pub struct NewTrackedPullRequest<'a> {
    pub workspace_id: &'a str,
    pub session_id: Option<&'a str>,
    pub repo: &'a str,
    pub number: u32,
    pub url: &'a str,
    pub tracked_by: &'a str,
}

const TRACKED_COLUMNS: &str =
    "id, workspace_id, session_id, repo, number, url, tracked_by, created_at";

fn tracked_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TrackedPullRequestRow> {
    Ok(TrackedPullRequestRow {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        session_id: row.get(2)?,
        repo: row.get(3)?,
        number: row.get(4)?,
        url: row.get(5)?,
        tracked_by: row.get(6)?,
        created_at: row.get(7)?,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceTaskRow {
    /// Where the task is kept: `github`.
    pub source: String,
    /// Which of that source's projects: `host/owner/name`.
    pub repo: String,
    /// What a person calls it there: `#91`.
    pub key: String,
    pub url: String,
    /// As it was when the workspace was started.
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceRow {
    pub id: String,
    pub project_id: String,
    pub kind: String,
    pub name: String,
    pub path: String,
    pub branch: Option<String>,
    /// The branch this workspace's branch was created from. `None` when Yardsort did not
    /// create the branch (an existing branch was opened, or a worktree was adopted) — which also
    /// means the branch is not ours to delete when undoing.
    pub base_branch: Option<String>,
    /// Archived: the worktree is gone from disk but the row, its branch and its session history
    /// are kept, so it can be restored.
    pub archived: bool,
    /// Forgotten: hidden from every list, kept only so its session history survives until the
    /// worktree is imported again. Folder and branch are untouched. Never set on `local`.
    pub forgotten: bool,
}

/// One harness conversation. See `migrations/0003_sessions.sql`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRow {
    pub id: String,
    pub workspace_id: String,
    pub harness_id: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub harness_session_id: Option<String>,
    pub title: String,
    /// What the user called this conversation; empty when they have not.
    pub label: String,
    pub forked_from: Option<String>,
    pub running: bool,
    pub exit_code: Option<i64>,
    pub pty_session_id: Option<String>,
    /// Milliseconds since the Unix epoch. The latest start: a resume moves it.
    pub started_at: i64,
    /// When the conversation first began, which a resume leaves alone.
    pub began_at: i64,
    pub ended_at: Option<i64>,
}

/// What is known about a session when it starts.
#[derive(Debug, Clone, Default)]
pub struct NewSession<'a> {
    pub id: &'a str,
    pub workspace_id: &'a str,
    pub harness_id: &'a str,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub harness_session_id: Option<&'a str>,
    pub title: &'a str,
    pub forked_from: Option<&'a str>,
    pub pty_session_id: &'a str,
    /// The whole first message, when this conversation started with one.
    pub prompt: Option<&'a str>,
}

/// One process in a workspace. See `migrations/0009_agent_runs_and_events.sql`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRow {
    pub id: String,
    pub workspace_id: String,
    pub session_id: Option<String>,
    /// `harness`, `shell` or `program`.
    pub kind: String,
    pub harness_id: Option<String>,
    pub harness_session_id: Option<String>,
    /// `None` until the process was spawned, and for ever if it never was.
    pub pty_session_id: Option<String>,
    /// `app` or `cli`.
    pub launched_by: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub exit_code: Option<i64>,
    /// `exited`, `interrupted` or `spawn_failed`, once ended.
    pub end_reason: Option<String>,
    pub collection: String,
}

/// What is known about a run before its process exists.
#[derive(Debug, Clone, Default)]
pub struct NewRun<'a> {
    pub id: &'a str,
    pub workspace_id: &'a str,
    pub session_id: Option<&'a str>,
    pub kind: &'a str,
    pub harness_id: Option<&'a str>,
    pub harness_session_id: Option<&'a str>,
    pub launched_by: &'a str,
}

/// One memory entry. See `migrations/0010_project_memory.sql`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryRow {
    pub id: String,
    pub project_id: String,
    pub text: String,
    /// `candidate`, `approved`, `rejected` or `revoked`.
    pub state: String,
    /// `user` or `agent`.
    pub author: String,
    pub harness_id: Option<String>,
    pub workspace_id: Option<String>,
    pub workspace_name: Option<String>,
    pub run_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// The host it was written or approved on, by name, when that is another host of the
    /// account; `None` for this installation's own.
    pub from_host: Option<String>,
    /// Another host's text for it, waiting for the person to settle.
    pub conflict: Option<MemoryConflict>,
}

/// Two hosts changed a synced note at once. The note's own text stands, and is what agents get,
/// until the person keeps one of the two or writes a third. See `migrations/0044_sync_notes.sql`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryConflict {
    /// The same on every host.
    pub id: String,
    pub text: String,
    /// The host the other text is from, by name.
    pub from: String,
    pub at: i64,
}

/// One change to a memory entry. See `migrations/0010_project_memory.sql`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryHistoryRow {
    pub at: i64,
    pub action: String,
    /// `user` or `agent`.
    pub by: String,
    /// The text an edit replaced.
    pub previous_text: Option<String>,
}

/// One attempt's outcome and its evidence. See `migrations/0011_workspace_outcomes.sql`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OutcomeRow {
    pub id: String,
    pub project_id: String,
    pub workspace_id: Option<String>,
    pub workspace_name: String,
    pub branch: Option<String>,
    pub base_branch: Option<String>,
    pub task: Option<String>,
    /// Comma-separated, first-seen order.
    pub harnesses: String,
    pub label: Option<String>,
    pub labeled_at: Option<i64>,
    pub ahead_at: Option<i64>,
    /// The branch's commit when last seen ahead of its base.
    pub ahead_tip: Option<String>,
    pub merged_at: Option<i64>,
    pub pr_number: Option<i64>,
    pub pr_state: Option<String>,
    pub ended: Option<String>,
    pub ended_at: Option<i64>,
    /// When the workspace was created. `None` for a row first written before this was kept,
    /// whose workspace was already gone.
    pub began_at: Option<i64>,
    /// When this row was first written, which may be as late as the workspace's deletion.
    pub created_at: i64,
    pub updated_at: i64,
}

/// What an outcome describes, copied from its workspace while the workspace is still there.
#[derive(Debug, Clone, Copy)]
pub struct OutcomeSnapshot<'a> {
    pub id: &'a str,
    pub project_id: &'a str,
    pub workspace_name: &'a str,
    pub branch: Option<&'a str>,
    pub base_branch: Option<&'a str>,
    pub task: Option<&'a str>,
    /// Comma-separated harness ids, first-seen order; empty keeps what was recorded.
    pub harnesses: &'a str,
}

/// What a proposal came to, decided inside the transaction that would add it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoryInsert {
    Added(String),
    /// The same text, ignoring ASCII case, is already in the project.
    Known {
        id: String,
        state: String,
    },
    /// As many candidates as are allowed already wait.
    Full,
}

/// A memory entry about to be written.
pub struct NewMemory<'a> {
    pub project_id: &'a str,
    pub text: &'a str,
    pub state: &'a str,
    pub author: &'a str,
    pub harness_id: Option<&'a str>,
    pub workspace_id: Option<&'a str>,
    pub workspace_name: Option<&'a str>,
    pub run_id: Option<&'a str>,
}

/// One recorded fact. See `migrations/0009_agent_runs_and_events.sql`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRow {
    pub seq: i64,
    pub id: String,
    pub schema_version: i64,
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub run_id: Option<String>,
    pub occurred_at: i64,
    pub received_at: i64,
    pub kind: String,
    pub producer: String,
    pub method: String,
    pub fidelity: String,
    pub source_key: Option<String>,
    pub privacy_class: String,
    /// JSON, whose shape depends on `kind` and `schema_version`.
    pub payload: String,
}

/// Which events [`Store::events_window`] reads.
#[derive(Debug, Clone, Copy)]
pub struct EventFilter<'a> {
    /// Any of these workspaces'. None is none at all.
    pub workspace_ids: &'a [String],
    pub privacy_class: &'a str,
    /// Only this session's, when given.
    pub session_id: Option<&'a str>,
}

/// Where [`Store::events_window`] starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventBound {
    /// The newest.
    Newest,
    /// The newest of those with a smaller sequence number.
    Before(i64),
    /// The oldest of those with a larger sequence number.
    After(i64),
}

#[derive(Debug, Clone, Default)]
pub struct NewEvent<'a> {
    pub id: &'a str,
    pub schema_version: u16,
    pub workspace_id: &'a str,
    pub session_id: Option<&'a str>,
    pub run_id: Option<&'a str>,
    pub occurred_at: i64,
    pub kind: &'a str,
    pub producer: &'a str,
    pub method: &'a str,
    pub fidelity: &'a str,
    /// What makes a second delivery of the same fact a no-op. `None` never deduplicates.
    pub source_key: Option<&'a str>,
    pub privacy_class: &'a str,
    pub payload: &'a str,
}

/// A counter of something that went wrong, or was merely noticed, while recording activity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticRow {
    pub name: String,
    pub count: i64,
    pub last_at: i64,
    pub last_detail: Option<String>,
}

/// One time a workflow was asked to run. See `migrations/0012_workflow_runs.sql`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRunRow {
    pub id: String,
    pub workflow_id: String,
    pub workflow_name: String,
    /// The workflow file as it was when the run was asked for.
    pub definition: String,
    pub project_id: Option<String>,
    /// `None` once the workspace is deleted; `workspace_name` keeps what it was called.
    pub workspace_id: Option<String>,
    pub workspace_name: String,
    /// A JSON object of strings.
    pub inputs: String,
    /// `queued`, `running`, `succeeded`, `failed` or `cancelled`.
    pub status: String,
    /// `app` or `cli`.
    pub requested_by: String,
    pub error: Option<String>,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    /// What the run found out about where it runs, as a JSON object. See
    /// `workflow::runs::Facts`.
    pub context: String,
}

impl WorkflowRunRow {
    pub fn active(&self) -> bool {
        matches!(self.status.as_str(), "queued" | "running")
    }
}

/// A pull request a run made in its own repository. See
/// `migrations/0040_workflow_run_pull_requests.sql`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunPullRequestRow {
    pub run_id: String,
    pub number: u32,
    pub url: String,
    pub title: String,
    /// `open`, `merged` or `closed`, as the forge said at the last look.
    pub state: String,
    pub draft: bool,
    pub opened_at: i64,
}

/// One step of a workflow run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowStepRow {
    pub run_id: String,
    pub step_id: String,
    pub position: i64,
    pub action: String,
    /// `pending`, `running`, `waiting`, `succeeded`, `failed`, `skipped` or `cancelled`.
    pub status: String,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    /// A JSON object of strings.
    pub outputs: String,
    pub note: Option<String>,
    /// A step outcome as JSON, when the step judged something. Null on older rows and on
    /// steps that produced none. See `workflow::engine::StepOutcome`.
    pub outcome: Option<String>,
    /// How many times this step has been entered. A loop does not reset it, and a restart
    /// does not add one.
    pub attempts: u32,
}

/// A named document stored on a run, as a later step and the run view read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowArtifactRow {
    pub run_id: String,
    pub name: String,
    pub step_id: String,
    /// `file`, `text`, `output`, `transcript`, `decision` or `verdict`.
    pub source: String,
    /// The path, the field, or `digest` / `raw`. Empty for text written in the file.
    pub detail: Option<String>,
    pub body: String,
    /// The body was cut at the size cap.
    pub truncated: bool,
    pub updated_at: i64,
    /// Which entry of the producing step wrote this body. Older ones stay in
    /// `workflow_artifact_versions`.
    pub attempt: u32,
}

/// What recording an approval did, or why it did not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalWrite {
    Recorded,
    MissingRun,
    MissingStep,
    /// The run is not running. `status` is the word the row has.
    RunEnded {
        status: String,
    },
    NotAnApproval,
    NotWaiting,
    AlreadyDecided,
    FeedbackRequired,
    NotADecision,
    /// No code has been issued for this step.
    NoCode,
    /// The code does not match the one shown in the app.
    WrongCode,
    /// Too many wrong codes. The app has to show a new one.
    CodeLocked,
    /// The stored round count is not one this build will run. The row is left as it is.
    CodeUnusable,
    /// This decision id was already used for a different action, step or note.
    Conflict,
    /// The attempt or the clarification round is no longer the one the phone was showing.
    /// A wrong-code try is not counted.
    Stale,
}

/// A decision stored for one approval step, before the engine has applied it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowApproval {
    /// `approved`, `rejected` or `changes_requested`.
    pub decision: String,
    pub feedback: Option<String>,
    pub actor: String,
    pub decided_at: i64,
}

/// A human wait, joined to its run. `artifact_refs` and `phase` are JSON text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowWaitRow {
    pub run_id: String,
    pub step_id: String,
    pub kind: String,
    pub blocked_on: String,
    pub action_needed: String,
    pub prompt: Option<String>,
    pub artifact_refs: String,
    pub phase: String,
    pub answer: Option<String>,
    pub actor: Option<String>,
    pub answered_at: Option<i64>,
    pub applied_at: Option<i64>,
    pub notified_at: Option<i64>,
    pub created_at: i64,
    pub workflow_id: String,
    pub workflow_name: String,
    pub workspace_name: String,
    pub run_status: String,
}

fn workflow_wait_from(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkflowWaitRow> {
    Ok(WorkflowWaitRow {
        run_id: row.get(0)?,
        step_id: row.get(1)?,
        kind: row.get(2)?,
        blocked_on: row.get(3)?,
        action_needed: row.get(4)?,
        prompt: row.get(5)?,
        artifact_refs: row.get(6)?,
        phase: row.get(7)?,
        answer: row.get(8)?,
        actor: row.get(9)?,
        answered_at: row.get(10)?,
        applied_at: row.get(11)?,
        notified_at: row.get(12)?,
        created_at: row.get(13)?,
        workflow_id: row.get(14)?,
        workflow_name: row.get(15)?,
        workspace_name: row.get(16)?,
        run_status: row.get(17)?,
    })
}

/// An artifact about to be stored. The body is already capped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWorkflowArtifact {
    pub name: String,
    pub source: String,
    pub detail: Option<String>,
    pub body: String,
    pub truncated: bool,
}

/// A run about to be queued, with its steps in file order as `(step id, action)`.
#[derive(Debug, Clone)]
pub struct NewWorkflowRun<'a> {
    pub id: &'a str,
    pub workflow_id: &'a str,
    pub workflow_name: &'a str,
    pub definition: &'a str,
    pub project_id: &'a str,
    pub workspace_id: &'a str,
    pub workspace_name: &'a str,
    pub inputs: &'a str,
    /// What was found out before queuing, as a JSON object.
    pub context: &'a str,
    pub requested_by: &'a str,
    pub steps: &'a [(&'a str, &'a str)],
}

/// Whether a run was queued, or refused because the same workflow is already running there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Queued {
    Queued,
    AlreadyRunning(String),
}

/// Whether a failed run was taken up again, or why not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Continued {
    /// It is running again. The steps that went back to pending, in file order.
    Continued(Vec<String>),
    /// There is no such run.
    Missing,
    /// It is not a failed run. Its status.
    NotFailed(String),
    /// The same workflow is queued or running in that workspace. That run's id.
    AlreadyRunning(String),
}

/// What a step moves to. Terminal states set its end time; the others its start time, once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    Pending,
    Running,
    Waiting,
    Succeeded,
    Failed,
    Skipped,
    Cancelled,
}

impl StepStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            StepStatus::Pending => "pending",
            StepStatus::Running => "running",
            StepStatus::Waiting => "waiting",
            StepStatus::Succeeded => "succeeded",
            StepStatus::Failed => "failed",
            StepStatus::Skipped => "skipped",
            StepStatus::Cancelled => "cancelled",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "pending" => StepStatus::Pending,
            "running" => StepStatus::Running,
            "waiting" => StepStatus::Waiting,
            "succeeded" => StepStatus::Succeeded,
            "failed" => StepStatus::Failed,
            "skipped" => StepStatus::Skipped,
            "cancelled" => StepStatus::Cancelled,
            _ => return None,
        })
    }

    pub fn is_final(self) -> bool {
        matches!(
            self,
            StepStatus::Succeeded
                | StepStatus::Failed
                | StepStatus::Skipped
                | StepStatus::Cancelled
        )
    }
}

mod smoke;
pub use smoke::*;

mod schedules;
pub use schedules::*;

mod pr_watches;
pub use pr_watches::*;

mod triggers;
pub use triggers::*;

mod unattended;
mod waiting;
pub use unattended::UnderWay;

mod sync;
pub use sync::*;

pub struct Store {
    conn: Mutex<Connection>,
}

/// How long to wait for another process to finish writing before giving up. Generous: the writes
/// here are single statements or small transactions, so anything approaching this means something
/// is wrong rather than merely busy.
const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Beside the database: a copy of it from just before the last upgrade. The version that was
/// running before the upgrade can still open it; the upgraded database it cannot.
pub fn copy_before_upgrade(database: &Path) -> std::path::PathBuf {
    let mut name = database.file_name().unwrap_or_default().to_os_string();
    name.push(".before-upgrade");
    database.with_file_name(name)
}

/// [`copy_before_upgrade`], when there is one this build can open.
pub fn readable_copy_before_upgrade(database: &Path) -> Option<std::path::PathBuf> {
    let copy = copy_before_upgrade(database);
    let conn =
        Connection::open_with_flags(&copy, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let schema: u32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .ok()?;
    (schema > 0 && schema as usize <= MIGRATIONS.len()).then_some(copy)
}

/// Why the database at `path` is not one for this build to open: it is gone, nothing has set it up,
/// or a newer Yardsort has upgraded it. `None` when it is. Nothing is created, upgraded or written to
/// find out. An error is none of these: it is there and could not be read, which may be over in a
/// moment.
pub fn why_not_ours(path: &Path) -> StoreResult<Option<String>> {
    if !path.try_exists()? {
        return Ok(Some("the database is gone".into()));
    }
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE;
    let conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    let schema: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let known = MIGRATIONS.len();
    Ok(match schema as usize {
        0 => Some("the database is empty: no Yardsort has set it up".into()),
        found if found > known => Some(format!(
            "a newer Yardsort has upgraded it: the database has schema {found}, and this build knows {known}"
        )),
        _ => None,
    })
}

/// Writes [`copy_before_upgrade`], replacing the one an earlier upgrade left. Written under
/// another name first, so a copy cut short never takes the place of a whole one.
fn keep_a_copy(conn: &Connection, database: &Path) -> StoreResult<()> {
    let copy = copy_before_upgrade(database);
    let mut name = copy.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".partial-{}", std::process::id()));
    let partial = copy.with_file_name(name);
    let _ = std::fs::remove_file(&partial);
    let written = conn
        .execute("VACUUM INTO ?1", [partial.to_string_lossy()])
        .map_err(StoreError::from)
        .and_then(|_| std::fs::rename(&partial, &copy).map_err(StoreError::from));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

/// Brings the database up to `migrations`, which is [`MIGRATIONS`] everywhere but in tests.
///
/// All of them in one transaction: an upgrade that stops partway leaves the schema it started
/// from, never one between. That matters for the copy. A retry copies again, and a copy of an
/// in-between schema would replace the only one the version before the upgrade can open.
fn upgrade(conn: &mut Connection, migrations: &[&str], path: Option<&Path>) -> StoreResult<()> {
    let applied: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let applied = applied as usize;
    if applied > migrations.len() {
        return Err(StoreError::TooNew {
            found: applied,
            known: migrations.len(),
        });
    }
    if applied == migrations.len() {
        return Ok(());
    }
    // An upgrade cannot be taken back: the version that was running before it will refuse the
    // database from now on. Going back to that version then means going back to this.
    if applied > 0 {
        if let Some(path) = path {
            if let Err(error) = keep_a_copy(conn, path) {
                eprintln!("yardsort: no copy of the database before upgrading it: {error}");
            }
        }
    }
    let tx = conn.transaction()?;
    for sql in &migrations[applied..] {
        tx.execute_batch(sql)?;
    }
    tx.pragma_update(
        None,
        "user_version",
        u32::try_from(migrations.len()).unwrap_or(u32::MAX),
    )?;
    tx.commit()?;
    Ok(())
}

fn write_remote_host(tx: &rusqlite::Transaction<'_>, host: &RemoteHostRow) -> StoreResult<()> {
    let same_server = tx
        .query_row(
            "SELECT server_id = ? AND host_id = ? FROM remote_host",
            params![host.server_id, host.host_id],
            |r| r.get::<_, bool>(0),
        )
        .optional()?
        .unwrap_or(false);
    if !same_server {
        tx.execute("DELETE FROM remote_grants", [])?;
        // The new host is linked to nothing; what synced as the old one stops here.
        sync::forget_sync(tx)?;
    }
    // `opened` is 1 for a host that is new, and stays what it was for one signing in again.
    tx.execute(
        "INSERT INTO remote_host
             (singleton, server_url, server_id, host_id, device_id, name, enabled_at, email,
              opened)
         VALUES (1, ?, ?, ?, ?, ?, ?, ?, 1)
         ON CONFLICT(singleton) DO UPDATE SET
             server_url = excluded.server_url, server_id = excluded.server_id,
             host_id = excluded.host_id, device_id = excluded.device_id,
             name = excluded.name, enabled_at = excluded.enabled_at,
             email = excluded.email",
        params![
            host.server_url,
            host.server_id,
            host.host_id,
            host.device_id,
            host.name,
            host.enabled_at,
            host.email
        ],
    )?;
    Ok(())
}

fn write_remote_computer(conn: &Connection, computer: &RemoteComputerRow) -> StoreResult<()> {
    conn.execute(
        "INSERT INTO remote_computer
             (singleton, server_url, server_id, device_id, name, signed_in_at, email)
         VALUES (1, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(singleton) DO UPDATE SET
             server_url = excluded.server_url, server_id = excluded.server_id,
             device_id = excluded.device_id, name = excluded.name,
             signed_in_at = excluded.signed_in_at, email = excluded.email",
        params![
            computer.server_url,
            computer.server_id,
            computer.device_id,
            computer.name,
            computer.signed_in_at,
            computer.email
        ],
    )?;
    Ok(())
}

struct ApprovalChallenge {
    decision: Option<String>,
    salt: Vec<u8>,
    hash: Vec<u8>,
    attempts: i64,
    rounds: i64,
}

/// The code a terminal presented, as the check saw it. The write accepts the decision
/// only when both the attempt count and this hash are still on the row.
struct CheckedCode {
    attempts: i64,
    hash: Vec<u8>,
}

/// Runs between a successful code check and the decision write, in tests only. A test
/// uses it to replace the code in that window. Production builds do not have the hook.
#[cfg(test)]
fn run_code_check_hook() {
    CODE_CHECK_HOOK.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook();
        }
    });
}

#[cfg(test)]
thread_local! {
    static CODE_CHECK_HOOK: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
}

/// Copy the current bodies into the version table. A row already stored for that
/// attempt is replaced, so the version matches the body that was used.
fn archive_step_artifacts(tx: &Connection, run_id: &str, step_id: &str) -> rusqlite::Result<usize> {
    tx.execute(
        "INSERT INTO workflow_artifact_versions
         (run_id, name, attempt, step_id, source, detail, body, truncated, created_at)
         SELECT run_id, name, attempt, step_id, source, detail, body, truncated, updated_at
         FROM workflow_artifacts WHERE run_id = ?1 AND step_id = ?2
         ON CONFLICT(run_id, name, attempt) DO UPDATE SET
           step_id = excluded.step_id,
           source = excluded.source,
           detail = excluded.detail,
           body = excluded.body,
           truncated = excluded.truncated,
           created_at = excluded.created_at",
        params![run_id, step_id],
    )
}

#[allow(clippy::too_many_arguments)]
fn keep_artifact_version(
    tx: &Connection,
    run_id: &str,
    name: &str,
    attempt: i64,
    step_id: &str,
    source: &str,
    detail: Option<&str>,
    body: &str,
    truncated: bool,
    now: i64,
) -> rusqlite::Result<usize> {
    tx.execute(
        "INSERT INTO workflow_artifact_versions
         (run_id, name, attempt, step_id, source, detail, body, truncated, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(run_id, name, attempt) DO UPDATE SET
           step_id = excluded.step_id,
           source = excluded.source,
           detail = excluded.detail,
           body = excluded.body,
           truncated = excluded.truncated,
           created_at = excluded.created_at",
        params![
            run_id,
            name,
            attempt,
            step_id,
            source,
            detail,
            body,
            i64::from(truncated),
            now,
        ],
    )
}

fn archive_named_artifact(tx: &Connection, run_id: &str, name: &str) -> rusqlite::Result<usize> {
    tx.execute(
        "INSERT INTO workflow_artifact_versions
         (run_id, name, attempt, step_id, source, detail, body, truncated, created_at)
         SELECT run_id, name, attempt, step_id, source, detail, body, truncated, updated_at
         FROM workflow_artifacts WHERE run_id = ?1 AND name = ?2
         ON CONFLICT(run_id, name, attempt) DO UPDATE SET
           step_id = excluded.step_id,
           source = excluded.source,
           detail = excluded.detail,
           body = excluded.body,
           truncated = excluded.truncated,
           created_at = excluded.created_at",
        params![run_id, name],
    )
}

/// Keep the current `changes-*` and `failure-*` bodies, then drop them from the table a
/// consumer reads. A step that runs again must not be handed a note from an earlier pass.
fn retire_step_feedback(tx: &Connection, run_id: &str, step_id: &str) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO workflow_artifact_versions
         (run_id, name, attempt, step_id, source, detail, body, truncated, created_at)
         SELECT run_id, name, attempt, step_id, source, detail, body, truncated, updated_at
         FROM workflow_artifacts
         WHERE run_id = ?1 AND step_id = ?2
           AND (name LIKE 'changes-%' OR name LIKE 'failure-%')
         ON CONFLICT(run_id, name, attempt) DO UPDATE SET
           step_id = excluded.step_id,
           source = excluded.source,
           detail = excluded.detail,
           body = excluded.body,
           truncated = excluded.truncated,
           created_at = excluded.created_at",
        params![run_id, step_id],
    )?;
    tx.execute(
        "DELETE FROM workflow_artifacts
         WHERE run_id = ?1 AND step_id = ?2
           AND (name LIKE 'changes-%' OR name LIKE 'failure-%')",
        params![run_id, step_id],
    )?;
    Ok(())
}

/// Smoke-test run ids a rewind is about to clear off `run_test` steps.
fn test_runs_a_rewind_clears(
    tx: &Connection,
    run_id: &str,
    steps: &[String],
) -> rusqlite::Result<Vec<String>> {
    let mut stmt = tx.prepare(
        "SELECT step_id, outputs FROM workflow_step_runs
         WHERE run_id = ?1 AND action = 'run_test'",
    )?;
    let rows = stmt.query_map(params![run_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut ids = Vec::new();
    for row in rows {
        let (step_id, outputs) = row?;
        if !steps.iter().any(|id| id == &step_id) {
            continue;
        }
        if let Some(test_run) = crate::workflow::engine::parse_outputs(&outputs)
            .get("run")
            .cloned()
        {
            ids.push(test_run);
        }
    }
    Ok(ids)
}

/// Remember who decided, before a rewind deletes the row. The next pass needs a new decision.
fn archive_approval(
    tx: &Connection,
    run_id: &str,
    step_id: &str,
    now: i64,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO workflow_approval_history
         (run_id, step_id, attempt, decision, feedback, actor, device_id, decided_at, archived_at)
         SELECT d.run_id, d.step_id, s.attempts, d.decision, d.feedback, d.actor, d.device_id,
                d.decided_at, ?3
         FROM workflow_approval_decisions d
         JOIN workflow_step_runs s ON s.run_id = d.run_id AND s.step_id = d.step_id
         WHERE d.run_id = ?1 AND d.step_id = ?2 AND d.decision IS NOT NULL
         ON CONFLICT(run_id, step_id, attempt) DO UPDATE SET
           decision = excluded.decision,
           feedback = excluded.feedback,
           actor = excluded.actor,
           device_id = excluded.device_id,
           decided_at = excluded.decided_at,
           archived_at = excluded.archived_at",
        params![run_id, step_id, now],
    )?;
    Ok(())
}

/// Remember a clarifying step's rounds and summary before a rewind removes them.
/// The next pass asks again. The earlier questions stay, at the step's attempt.
fn archive_clarification(
    tx: &Connection,
    run_id: &str,
    step_id: &str,
    now: i64,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO workflow_clarification_history
         (run_id, step_id, attempt, round, questions, answer, actor, device_id, asked_at,
          answered_at, applied_at, typed_at, archived_at)
         SELECT r.run_id, r.step_id, s.attempts, r.round, r.questions, r.answer, r.actor,
                r.device_id, r.asked_at, r.answered_at, r.applied_at, r.typed_at, ?3
         FROM workflow_clarification_rounds r
         JOIN workflow_step_runs s ON s.run_id = r.run_id AND s.step_id = r.step_id
         WHERE r.run_id = ?1 AND r.step_id = ?2
         ON CONFLICT(run_id, step_id, attempt, round) DO UPDATE SET
           questions = excluded.questions,
           answer = excluded.answer,
           actor = excluded.actor,
           device_id = excluded.device_id,
           asked_at = excluded.asked_at,
           answered_at = excluded.answered_at,
           applied_at = excluded.applied_at,
           typed_at = excluded.typed_at,
           archived_at = excluded.archived_at",
        params![run_id, step_id, now],
    )?;
    tx.execute(
        "INSERT INTO workflow_clarification_summary_history
         (run_id, step_id, attempt, summary, recorded_at, archived_at)
         SELECT u.run_id, u.step_id, s.attempts, u.summary, u.recorded_at, ?3
         FROM workflow_clarification_summaries u
         JOIN workflow_step_runs s ON s.run_id = u.run_id AND s.step_id = u.step_id
         WHERE u.run_id = ?1 AND u.step_id = ?2
         ON CONFLICT(run_id, step_id, attempt) DO UPDATE SET
           summary = excluded.summary,
           recorded_at = excluded.recorded_at,
           archived_at = excluded.archived_at",
        params![run_id, step_id, now],
    )?;
    Ok(())
}

/// The attempt number to store on an artifact this step is writing now.
fn attempt_of(tx: &Connection, run_id: &str, step_id: &str) -> rusqlite::Result<i64> {
    let found: Option<i64> = tx
        .query_row(
            "SELECT attempts FROM workflow_step_runs WHERE run_id = ?1 AND step_id = ?2",
            params![run_id, step_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.unwrap_or(1).max(1))
}

/// Why an answer update matched nothing. `None` when the question is still open.
fn answer_refused(
    conn: &Connection,
    run_id: &str,
    step_id: &str,
    code_checked: bool,
) -> StoreResult<Option<crate::workflow::waits::AnswerWrite>> {
    use crate::workflow::waits::AnswerWrite;
    let run_status: Option<String> = conn
        .query_row(
            "SELECT status FROM workflow_runs WHERE id = ?1",
            params![run_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(run_status) = run_status else {
        return Ok(Some(AnswerWrite::Missing));
    };
    if run_status != "running" {
        return Ok(Some(AnswerWrite::RunEnded { status: run_status }));
    }
    let step_status: Option<String> = conn
        .query_row(
            "SELECT status FROM workflow_step_runs WHERE run_id = ?1 AND step_id = ?2",
            params![run_id, step_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(step_status) = step_status else {
        return Ok(Some(AnswerWrite::Missing));
    };
    if step_status != "waiting" {
        return Ok(Some(AnswerWrite::NotWaiting));
    }
    let wait: Option<(String, Option<String>, i64)> = conn
        .query_row(
            "SELECT kind, answer, attempts FROM workflow_waits
             WHERE run_id = ?1 AND step_id = ?2",
            params![run_id, step_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((kind, answer, attempts)) = wait else {
        return Ok(Some(AnswerWrite::Missing));
    };
    if kind != "question" {
        return Ok(Some(AnswerWrite::NotAQuestion));
    }
    if answer.is_some() {
        return Ok(Some(AnswerWrite::AlreadyAnswered));
    }
    if code_checked {
        return Ok(Some(if attempts >= crate::workflow::code::ATTEMPT_LIMIT {
            AnswerWrite::CodeLocked
        } else {
            AnswerWrite::WrongCode
        }));
    }
    Ok(None)
}

fn answer_challenge(
    conn: &Connection,
    run_id: &str,
    step_id: &str,
) -> StoreResult<Option<ApprovalChallenge>> {
    Ok(conn
        .query_row(
            "SELECT code_salt, code_hash, attempts, code_rounds
             FROM workflow_waits
             WHERE run_id = ?1 AND step_id = ?2 AND kind = 'question'
               AND answer IS NULL AND code_hash IS NOT NULL",
            params![run_id, step_id],
            |row| {
                Ok(ApprovalChallenge {
                    decision: None,
                    salt: row.get(0)?,
                    hash: row.get(1)?,
                    attempts: row.get(2)?,
                    rounds: row.get(3)?,
                })
            },
        )
        .optional()?)
}

fn approval_challenge(
    conn: &Connection,
    run_id: &str,
    step_id: &str,
) -> StoreResult<Option<ApprovalChallenge>> {
    Ok(conn
        .query_row(
            "SELECT decision, code_salt, code_hash, attempts, code_rounds
             FROM workflow_approval_decisions WHERE run_id = ?1 AND step_id = ?2",
            params![run_id, step_id],
            |row| {
                Ok(ApprovalChallenge {
                    decision: row.get(0)?,
                    salt: row.get(1)?,
                    hash: row.get(2)?,
                    attempts: row.get(3)?,
                    rounds: row.get(4)?,
                })
            },
        )
        .optional()?)
}

/// What storing one remote action did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RemoteTaken {
    /// This id was new. `outcome` is what was stored.
    Fresh(String),
    /// This id was already stored, with the same fingerprint.
    Same(String),
    /// This id was already stored for a different action, step or note.
    Conflict,
}

/// A phone's decision. A retry of (`device_id`, `key`) returns the stored outcome and does
/// not apply again. `fingerprint` hashes the run, the device, the action, the step and the
/// note, not the one-time code. `attempt` and `round` are what the phone was showing.
#[derive(Debug, Clone)]
pub(crate) struct PhoneStamp {
    pub key: String,
    pub device_id: String,
    pub fingerprint: String,
    pub attempt: u32,
    pub round: u32,
}

/// How long a stored remote decision is kept. A lost reply is retried at once. Seven days
/// covers a phone that comes back after the weekend, and then the row is removed.
const REMOTE_ACTION_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;

fn remote_prior(
    conn: &Connection,
    stamp: &PhoneStamp,
) -> rusqlite::Result<Option<(String, String)>> {
    conn.query_row(
        "SELECT outcome, fingerprint FROM workflow_remote_actions
         WHERE device_id = ?1 AND decision_id = ?2",
        params![stamp.device_id, stamp.key],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
}

/// The step attempt and the open clarification round. Round 0 means this step is not asking.
/// None when that step is not on the run: a missing step is not attempt 0.
fn generation_of(
    conn: &Connection,
    run_id: &str,
    step_id: &str,
) -> rusqlite::Result<Option<(u32, u32)>> {
    let attempt: Option<i64> = conn
        .query_row(
            "SELECT attempts FROM workflow_step_runs WHERE run_id = ?1 AND step_id = ?2",
            params![run_id, step_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(attempt) = attempt else {
        return Ok(None);
    };
    let round: Option<i64> = conn.query_row(
        "SELECT MAX(round) FROM workflow_clarification_rounds
         WHERE run_id = ?1 AND step_id = ?2 AND answer IS NULL AND applied_at IS NULL",
        params![run_id, step_id],
        |row| row.get(0),
    )?;
    Ok(Some((
        u32::try_from(attempt).unwrap_or(0),
        u32::try_from(round.unwrap_or(0)).unwrap_or(0),
    )))
}

fn generation_matches(
    conn: &Connection,
    stamp: &PhoneStamp,
    run_id: &str,
    step_id: &str,
) -> rusqlite::Result<bool> {
    Ok(generation_of(conn, run_id, step_id)?
        .is_some_and(|(attempt, round)| attempt == stamp.attempt && round == stamp.round))
}

fn remember_action(
    conn: &Connection,
    stamp: &PhoneStamp,
    run_id: &str,
    step_id: &str,
    outcome: &str,
) -> rusqlite::Result<()> {
    let now = now_ms();
    conn.execute(
        "DELETE FROM workflow_remote_actions WHERE created_at < ?1",
        [now.saturating_sub(REMOTE_ACTION_RETENTION_MS)],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO workflow_remote_actions
         (device_id, decision_id, run_id, step_id, outcome, fingerprint, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            stamp.device_id,
            stamp.key,
            run_id,
            step_id,
            outcome,
            stamp.fingerprint,
            now
        ],
    )?;
    Ok(())
}

pub(crate) fn approval_stored(result: &ApprovalWrite) -> String {
    match result {
        ApprovalWrite::Recorded => "recorded".to_owned(),
        ApprovalWrite::MissingRun => "missing_run".to_owned(),
        ApprovalWrite::MissingStep => "missing_step".to_owned(),
        ApprovalWrite::RunEnded { status } => format!("run_ended:{status}"),
        ApprovalWrite::NotAnApproval => "not_an_approval".to_owned(),
        ApprovalWrite::NotWaiting => "not_waiting".to_owned(),
        ApprovalWrite::AlreadyDecided => "already_decided".to_owned(),
        ApprovalWrite::FeedbackRequired => "feedback_required".to_owned(),
        ApprovalWrite::NotADecision => "not_a_decision".to_owned(),
        ApprovalWrite::NoCode => "no_code".to_owned(),
        ApprovalWrite::WrongCode => "wrong_code".to_owned(),
        ApprovalWrite::CodeLocked => "code_locked".to_owned(),
        ApprovalWrite::CodeUnusable => "code_unusable".to_owned(),
        ApprovalWrite::Conflict => "conflict".to_owned(),
        ApprovalWrite::Stale => "stale".to_owned(),
    }
}

fn approval_from_stored(outcome: &str) -> ApprovalWrite {
    match outcome {
        "recorded" => ApprovalWrite::Recorded,
        "missing_run" => ApprovalWrite::MissingRun,
        "missing_step" => ApprovalWrite::MissingStep,
        "not_an_approval" => ApprovalWrite::NotAnApproval,
        "not_waiting" => ApprovalWrite::NotWaiting,
        "already_decided" => ApprovalWrite::AlreadyDecided,
        "feedback_required" => ApprovalWrite::FeedbackRequired,
        "not_a_decision" => ApprovalWrite::NotADecision,
        "no_code" => ApprovalWrite::NoCode,
        "wrong_code" => ApprovalWrite::WrongCode,
        "code_locked" => ApprovalWrite::CodeLocked,
        "code_unusable" => ApprovalWrite::CodeUnusable,
        "conflict" => ApprovalWrite::Conflict,
        "stale" => ApprovalWrite::Stale,
        other => ApprovalWrite::RunEnded {
            status: other
                .strip_prefix("run_ended:")
                .unwrap_or("unknown")
                .to_owned(),
        },
    }
}

/// Store a phone outcome that did not need the decision write, or return the one already
/// stored for this id. A window decision (`stamp` none) is unchanged.
fn close_approval(
    tx: rusqlite::Transaction<'_>,
    stamp: Option<&PhoneStamp>,
    run_id: &str,
    step_id: &str,
    outcome: ApprovalWrite,
    keep: bool,
) -> StoreResult<ApprovalWrite> {
    if let Some(stamp) = stamp {
        if let Some((prior, fingerprint)) = remote_prior(&tx, stamp)? {
            return Ok(if fingerprint == stamp.fingerprint {
                approval_from_stored(&prior)
            } else {
                ApprovalWrite::Conflict
            });
        }
        remember_action(&tx, stamp, run_id, step_id, &approval_stored(&outcome))?;
        tx.commit()?;
        return Ok(outcome);
    }
    if keep {
        tx.commit()?;
    }
    Ok(outcome)
}

pub(crate) fn answer_stored(result: &crate::workflow::waits::AnswerWrite) -> String {
    use crate::workflow::waits::AnswerWrite;
    match result {
        AnswerWrite::Recorded => "recorded".to_owned(),
        AnswerWrite::Missing => "missing".to_owned(),
        AnswerWrite::NotAQuestion => "not_a_question".to_owned(),
        AnswerWrite::AlreadyAnswered => "already_answered".to_owned(),
        AnswerWrite::NotWaiting => "not_waiting".to_owned(),
        AnswerWrite::RunEnded { status } => format!("run_ended:{status}"),
        AnswerWrite::WrongCode => "wrong_code".to_owned(),
        AnswerWrite::CodeLocked => "code_locked".to_owned(),
        AnswerWrite::NoCode => "no_code".to_owned(),
        AnswerWrite::CodeUnusable => "code_unusable".to_owned(),
        AnswerWrite::Conflict => "conflict".to_owned(),
        AnswerWrite::Stale => "stale".to_owned(),
    }
}

fn answer_from_stored(outcome: &str) -> crate::workflow::waits::AnswerWrite {
    use crate::workflow::waits::AnswerWrite;
    match outcome {
        "recorded" => AnswerWrite::Recorded,
        "missing" => AnswerWrite::Missing,
        "not_a_question" => AnswerWrite::NotAQuestion,
        "already_answered" => AnswerWrite::AlreadyAnswered,
        "not_waiting" => AnswerWrite::NotWaiting,
        "wrong_code" => AnswerWrite::WrongCode,
        "code_locked" => AnswerWrite::CodeLocked,
        "no_code" => AnswerWrite::NoCode,
        "code_unusable" => AnswerWrite::CodeUnusable,
        "conflict" => AnswerWrite::Conflict,
        "stale" => AnswerWrite::Stale,
        other => AnswerWrite::RunEnded {
            status: other
                .strip_prefix("run_ended:")
                .unwrap_or("unknown")
                .to_owned(),
        },
    }
}

fn close_answer(
    tx: rusqlite::Transaction<'_>,
    stamp: Option<&PhoneStamp>,
    run_id: &str,
    step_id: &str,
    outcome: crate::workflow::waits::AnswerWrite,
    keep: bool,
) -> StoreResult<crate::workflow::waits::AnswerWrite> {
    if let Some(stamp) = stamp {
        if let Some((prior, fingerprint)) = remote_prior(&tx, stamp)? {
            return Ok(if fingerprint == stamp.fingerprint {
                answer_from_stored(&prior)
            } else {
                crate::workflow::waits::AnswerWrite::Conflict
            });
        }
        remember_action(&tx, stamp, run_id, step_id, &answer_stored(&outcome))?;
        tx.commit()?;
        return Ok(outcome);
    }
    if keep {
        tx.commit()?;
    }
    Ok(outcome)
}

impl Store {
    pub fn open(path: &Path) -> StoreResult<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Self::prepare(Connection::open(path)?, Some(path))
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self::prepare(Connection::open_in_memory().unwrap(), None).unwrap()
    }

    fn prepare(mut conn: Connection, path: Option<&Path>) -> StoreResult<Self> {
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // More than one process opens this database — the app and the `ys` CLI. WAL lets them
        // read side by side, but only one may write at a time, so the loser of a race has to
        // wait its turn. rusqlite already defaults to a five-second busy timeout; it is set
        // here so the value is ours rather than a dependency's default.
        conn.busy_timeout(BUSY_TIMEOUT)?;
        // The timeout alone is not enough. A `BEGIN DEFERRED` that reads first and writes second
        // — which is what every write in this file does — cannot wait for the write lock without
        // risking deadlock, so SQLite refuses it outright rather than calling the busy handler.
        // Taking the lock up front is what actually lets two processes write.
        conn.set_transaction_behavior(TransactionBehavior::Immediate);

        upgrade(&mut conn, MIGRATIONS, path)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn mark_workspace_preparation(&self, id: &str) -> StoreResult<()> {
        self.conn().execute(
            "INSERT OR IGNORE INTO workspace_preparation (workspace_id) VALUES (?)",
            [id],
        )?;
        Ok(())
    }

    pub fn prepares_workspace(&self, id: &str) -> StoreResult<bool> {
        Ok(self.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM workspace_preparation WHERE workspace_id = ?)",
            [id],
            |row| row.get(0),
        )?)
    }

    pub fn project_automation(&self, id: &str) -> StoreResult<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT config FROM project_automation WHERE project_id = ?",
                [id],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn set_project_automation(&self, id: &str, config: &str) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO project_automation (project_id, config) VALUES (?, ?) ON CONFLICT(project_id) DO UPDATE SET config = excluded.config",
            params![id, config],
        )?;
        Ok(())
    }

    /// Insert a project together with its `local` workspace, at the end of the list.
    pub fn add_project(&self, name: &str, root_path: &str) -> StoreResult<ProjectRow> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let project = ProjectRow {
            id: new_id(),
            name: name.to_owned(),
            root_path: root_path.to_owned(),
        };
        let next: i64 = tx.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM projects",
            [],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO projects (id, name, root_path, sort_order, created_at) VALUES (?, ?, ?, ?, ?)",
            params![project.id, project.name, project.root_path, next, now_ms()],
        )?;
        tx.execute(
            "INSERT INTO workspaces (id, project_id, kind, name, path, created_at)
             VALUES (?, ?, 'local', 'local', ?, ?)",
            params![new_id(), project.id, project.root_path, now_ms()],
        )?;
        tx.commit()?;
        Ok(project)
    }

    /// The projects on show. A removed one is left out; see [`Self::removed_project_by_root`].
    pub fn projects(&self) -> StoreResult<Vec<ProjectRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, name, root_path FROM projects WHERE removed = 0
             ORDER BY sort_order, created_at",
        )?;
        let rows = stmt.query_map([], project_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// A project removed with its history kept, if that folder was one: opening it again is a
    /// revival, not a fresh add.
    pub fn removed_project_by_root(&self, root_path: &str) -> StoreResult<Option<ProjectRow>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT id, name, root_path FROM projects WHERE root_path = ? AND removed = 1",
                [root_path],
                project_from_row,
            )
            .optional()?)
    }

    /// Show a removed project again, at the end of the list like a project just added.
    pub fn revive_project(&self, id: &str) -> StoreResult<bool> {
        Ok(self.conn().execute(
            "UPDATE projects SET removed = 0,
                 sort_order = (SELECT COALESCE(MAX(sort_order), -1) + 1 FROM projects)
             WHERE id = ? AND removed = 1",
            [id],
        )? > 0)
    }

    pub fn project_by_root(&self, root_path: &str) -> StoreResult<Option<ProjectRow>> {
        Ok(self
            .projects()?
            .into_iter()
            .find(|project| project.root_path == root_path))
    }

    /// Workspaces of every project on show: `local` first, then active ones, then archived ones.
    /// Forgotten ones, and those of removed projects, are left out; [`Self::workspace`] still
    /// finds them by id.
    pub fn workspaces(&self) -> StoreResult<Vec<WorkspaceRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {WORKSPACE_COLUMNS} FROM workspaces
             WHERE forgotten = 0 AND project_id IN (SELECT id FROM projects WHERE removed = 0)
             ORDER BY project_id, kind = 'local' DESC, status = 'active' DESC, sort_order, created_at",
        ))?;
        let rows = stmt.query_map([], workspace_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every path Yardsort has a row for, forgotten ones included: what adoption must not touch.
    pub fn workspace_paths(&self) -> StoreResult<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT path FROM workspaces")?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn workspace(&self, id: &str) -> StoreResult<Option<WorkspaceRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {WORKSPACE_COLUMNS} FROM workspaces WHERE id = ?"),
                [id],
                workspace_from_row,
            )
            .optional()?)
    }

    /// Record that a workspace was started from a task. Saying so twice changes nothing.
    pub fn link_task(&self, workspace_id: &str, task: &WorkspaceTaskRow) -> StoreResult<()> {
        let at = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let added = tx.execute(
            "INSERT OR IGNORE INTO workspace_tasks
                 (workspace_id, source, repo, key, url, title, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![
                workspace_id,
                task.source,
                task.repo,
                task.key,
                task.url,
                task.title,
                at
            ],
        )?;
        if added > 0 {
            sync::queue_workspace(&tx, workspace_id, at)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The tasks a workspace was started from, oldest first.
    pub fn workspace_tasks(&self, workspace_id: &str) -> StoreResult<Vec<WorkspaceTaskRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT source, repo, key, url, title FROM workspace_tasks
             WHERE workspace_id = ? ORDER BY created_at, rowid",
        )?;
        let rows = stmt.query_map([workspace_id], |row| {
            Ok(WorkspaceTaskRow {
                source: row.get(0)?,
                repo: row.get(1)?,
                key: row.get(2)?,
                url: row.get(3)?,
                title: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Follow a pull request in another repository with a workspace. Saying so twice changes
    /// nothing: the row already there is returned, with `false`. A session the first time did
    /// not know is filled in by a later one that does.
    pub fn track_pull_request(
        &self,
        new: &NewTrackedPullRequest<'_>,
    ) -> StoreResult<(TrackedPullRequestRow, bool)> {
        let conn = self.conn();
        let added = conn.execute(
            "INSERT OR IGNORE INTO tracked_pull_requests
                 (id, workspace_id, session_id, repo, number, url, tracked_by, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                uuid::Uuid::new_v4().to_string(),
                new.workspace_id,
                new.session_id,
                new.repo,
                new.number,
                new.url,
                new.tracked_by,
                now_ms()
            ],
        )? > 0;
        if !added && new.session_id.is_some() {
            conn.execute(
                "UPDATE tracked_pull_requests SET session_id = ?
                 WHERE workspace_id = ? AND url = ? AND session_id IS NULL",
                params![new.session_id, new.workspace_id, new.url],
            )?;
        }
        let row = conn.query_row(
            &format!(
                "SELECT {TRACKED_COLUMNS} FROM tracked_pull_requests
                 WHERE workspace_id = ? AND url = ?"
            ),
            params![new.workspace_id, new.url],
            tracked_from_row,
        )?;
        Ok((row, added))
    }

    /// The pull requests a workspace follows elsewhere, newest tracked first.
    pub fn tracked_pull_requests(
        &self,
        workspace_id: &str,
    ) -> StoreResult<Vec<TrackedPullRequestRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {TRACKED_COLUMNS} FROM tracked_pull_requests
             WHERE workspace_id = ? ORDER BY created_at DESC, rowid DESC"
        ))?;
        let rows = stmt.query_map([workspace_id], tracked_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every pull request the project's shown workspaces follow elsewhere, newest tracked
    /// first. A forgotten workspace's are kept for when it comes back, and not listed.
    pub fn tracked_pull_requests_in_project(
        &self,
        project_id: &str,
    ) -> StoreResult<Vec<TrackedPullRequestRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT t.id, t.workspace_id, t.session_id, t.repo, t.number, t.url, t.tracked_by,
                    t.created_at
             FROM tracked_pull_requests t JOIN workspaces w ON w.id = t.workspace_id
             WHERE w.project_id = ? AND w.forgotten = 0
             ORDER BY t.created_at DESC, t.rowid DESC",
        )?;
        let rows = stmt.query_map([project_id], tracked_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// When a run was asked for and ended, for tests that keep a made-up clock.
    #[cfg(test)]
    pub(crate) fn set_workflow_run_times(
        &self,
        id: &str,
        created_at: i64,
        ended_at: Option<i64>,
    ) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE workflow_runs SET created_at = ?, ended_at = ? WHERE id = ?",
            params![created_at, ended_at, id],
        )?;
        Ok(())
    }

    /// When a tracked pull request was tracked, for tests that keep a made-up clock.
    #[cfg(test)]
    pub(crate) fn set_tracked_at(&self, id: &str, at: i64) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE tracked_pull_requests SET created_at = ? WHERE id = ?",
            params![at, id],
        )?;
        Ok(())
    }

    /// Stop following one, by its id or its link. Returns whether there was one.
    pub fn untrack_pull_request(&self, workspace_id: &str, id_or_url: &str) -> StoreResult<bool> {
        Ok(self.conn().execute(
            "DELETE FROM tracked_pull_requests WHERE workspace_id = ? AND (id = ? OR url = ?)",
            params![workspace_id, id_or_url, id_or_url],
        )? > 0)
    }

    /// The forgotten row for a path, if there is one: importing that worktree again revives it.
    pub fn forgotten_workspace_at(&self, path: &str) -> StoreResult<Option<WorkspaceRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {WORKSPACE_COLUMNS} FROM workspaces WHERE path = ? AND forgotten = 1"
                ),
                [path],
                workspace_from_row,
            )
            .optional()?)
    }

    pub fn project(&self, id: &str) -> StoreResult<Option<ProjectRow>> {
        Ok(self
            .projects()?
            .into_iter()
            .find(|project| project.id == id))
    }

    /// Record a worktree workspace, after `local` and any earlier ones.
    pub fn add_worktree(
        &self,
        project_id: &str,
        name: &str,
        path: &str,
        branch: Option<&str>,
        base_branch: Option<&str>,
    ) -> StoreResult<WorkspaceRow> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let id = new_id();
        let at = now_ms();
        tx.execute(
            "INSERT INTO workspaces (id, project_id, kind, name, path, branch, base_branch, sort_order, created_at)
             VALUES (?1, ?2, 'worktree', ?3, ?4, ?5, ?6,
                     (SELECT COALESCE(MAX(sort_order), 0) + 1 FROM workspaces WHERE project_id = ?2), ?7)",
            params![id, project_id, name, path, branch, base_branch, at],
        )?;
        sync::queue_workspace(&tx, &id, at)?;
        tx.commit()?;
        Ok(WorkspaceRow {
            id,
            project_id: project_id.to_owned(),
            kind: "worktree".to_owned(),
            name: name.to_owned(),
            path: path.to_owned(),
            branch: branch.map(str::to_owned),
            base_branch: base_branch.map(str::to_owned),
            archived: false,
            forgotten: false,
        })
    }

    /// Like [`Self::add_worktree`], but a path that is already a workspace is left alone and
    /// `None` comes back. Adoption uses this: finding a worktree twice must not list it twice.
    pub fn add_worktree_if_new(
        &self,
        project_id: &str,
        name: &str,
        path: &str,
        branch: Option<&str>,
    ) -> StoreResult<Option<WorkspaceRow>> {
        let known: bool = self.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM workspaces WHERE path = ?)",
            [path],
            |row| row.get(0),
        )?;
        if known {
            return Ok(None);
        }
        match self.add_worktree(project_id, name, path, branch, None) {
            Ok(row) => Ok(Some(row)),
            // Someone else recorded it between our look and our insert: same outcome.
            Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(error, _)))
                if error.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Ok(None)
            }
            Err(other) => Err(other),
        }
    }

    /// Forget a worktree workspace. `local` rows cannot be removed this way.
    pub fn remove_worktree(&self, id: &str) -> StoreResult<bool> {
        self.change_workspace(
            id,
            "DELETE FROM workspaces WHERE id = ?1 AND kind = 'worktree'",
            params![id],
        )
    }

    /// Run one statement that changes a workspace, and queue what it means for sync, in one step.
    fn change_workspace(
        &self,
        id: &str,
        sql: &str,
        params: impl rusqlite::Params,
    ) -> StoreResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let changed = tx.execute(sql, params)? > 0;
        if changed {
            sync::queue_workspace(&tx, id, now_ms())?;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Give a workspace a new display name. Its folder and branch keep theirs.
    pub fn rename_workspace(&self, id: &str, name: &str) -> StoreResult<bool> {
        self.change_workspace(
            id,
            "UPDATE workspaces SET name = ?1 WHERE id = ?2 AND kind = 'worktree'",
            params![name, id],
        )
    }

    pub fn set_workspace_archived(&self, id: &str, archived: bool) -> StoreResult<bool> {
        let status = if archived { "archived" } else { "active" };
        self.change_workspace(
            id,
            "UPDATE workspaces SET status = ?1 WHERE id = ?2 AND kind = 'worktree'",
            params![status, id],
        )
    }

    /// Stop showing a worktree workspace. With `keep_history` the row stays, hidden, so its
    /// conversations are still there when the worktree is imported again; without it the row
    /// and its sessions go. `local` cannot be forgotten either way.
    pub fn forget_workspace(&self, id: &str, keep_history: bool) -> StoreResult<bool> {
        if !keep_history {
            return self.remove_worktree(id);
        }
        self.change_workspace(
            id,
            "UPDATE workspaces SET forgotten = 1 WHERE id = ?1 AND kind = 'worktree'",
            params![id],
        )
    }

    /// Show a forgotten workspace again, active and on whatever branch its worktree has now.
    pub fn revive_workspace(&self, id: &str, branch: Option<&str>) -> StoreResult<bool> {
        self.change_workspace(
            id,
            "UPDATE workspaces SET forgotten = 0, status = 'active', branch = ?1
             WHERE id = ?2 AND kind = 'worktree' AND forgotten = 1",
            params![branch, id],
        )
    }

    // --- sessions -----------------------------------------------------------------------------

    pub fn add_session(&self, new: &NewSession<'_>) -> StoreResult<()> {
        let now = now_ms();
        self.conn().execute(
            "INSERT INTO sessions (id, workspace_id, harness_id, model, effort, harness_session_id,
                                   title, forked_from, state, pty_session_id, started_at, began_at,
                                   prompt)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'running', ?, ?, ?, ?)",
            params![
                new.id,
                new.workspace_id,
                new.harness_id,
                new.model,
                new.effort,
                new.harness_session_id,
                new.title,
                new.forked_from,
                new.pty_session_id,
                now,
                now,
                new.prompt
            ],
        )?;
        Ok(())
    }

    pub fn session(&self, id: &str) -> StoreResult<Option<SessionRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {SESSION_COLUMNS} FROM sessions WHERE id = ?"),
                [id],
                session_from_row,
            )
            .optional()?)
    }

    /// A workspace's sessions, most recently started first.
    pub fn sessions(&self, workspace_id: &str) -> StoreResult<Vec<SessionRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {SESSION_COLUMNS} FROM sessions WHERE workspace_id = ?
             ORDER BY started_at DESC, rowid DESC"
        ))?;
        let rows = stmt.query_map([workspace_id], session_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every workspace's sessions at once, most recently started first.
    ///
    /// For asking "which record does this running process belong to?" without a workspace in
    /// hand — which is where `ys attach` starts from, since it is given a process.
    pub fn all_sessions(&self) -> StoreResult<Vec<SessionRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {SESSION_COLUMNS} FROM sessions ORDER BY started_at DESC, rowid DESC"
        ))?;
        let rows = stmt.query_map([], session_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// What the user asked for in a workspace: the first message of each of its conversations
    /// that had one, oldest first.
    pub fn session_prompts(&self, workspace_id: &str) -> StoreResult<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT prompt FROM sessions WHERE workspace_id = ? AND prompt IS NOT NULL
             ORDER BY rowid",
        )?;
        let rows = stmt.query_map([workspace_id], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The conversations in a workspace that were started with a first message, by record id.
    pub fn prompted_sessions(&self, workspace_id: &str) -> StoreResult<HashSet<String>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare("SELECT id FROM sessions WHERE workspace_id = ? AND prompt IS NOT NULL")?;
        let rows = stmt.query_map([workspace_id], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The conversation the workspace's task was given to: the oldest one with a first message.
    pub fn task_session(&self, workspace_id: &str) -> StoreResult<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT id FROM sessions WHERE workspace_id = ? AND prompt IS NOT NULL
                 ORDER BY rowid LIMIT 1",
                [workspace_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// What a conversation is called in lists.
    pub fn set_session_title(&self, id: &str, title: &str) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE sessions SET title = ? WHERE id = ?",
            params![title, id],
        )?;
        Ok(())
    }

    /// What the user calls a conversation. Empty clears it. `false` when there is no such
    /// conversation.
    pub fn set_session_label(&self, id: &str, label: &str) -> StoreResult<bool> {
        let changed = self.conn().execute(
            "UPDATE sessions SET label = ? WHERE id = ?",
            params![label, id],
        )?;
        Ok(changed > 0)
    }

    /// Whether a conversation has ever received standing instructions. See
    /// `migrations/0049_session_instructions.sql`.
    pub fn set_session_given_instructions(&self, id: &str, given: bool) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE sessions SET given_instructions = ? WHERE id = ?",
            params![given, id],
        )?;
        Ok(())
    }

    /// See [`Self::set_session_given_instructions`]. `false` for a conversation not on record.
    pub fn session_given_instructions(&self, id: &str) -> StoreResult<bool> {
        Ok(self
            .conn()
            .query_row(
                "SELECT given_instructions FROM sessions WHERE id = ?",
                params![id],
                |row| row.get::<_, bool>(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// A resumed session runs again, in a new PTY.
    pub fn mark_session_running(&self, id: &str, pty_session_id: &str) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE sessions SET state = 'running', pty_session_id = ?, exit_code = NULL,
                                 ended_at = NULL, started_at = ?
             WHERE id = ?",
            params![pty_session_id, now_ms(), id],
        )?;
        Ok(())
    }

    /// The process behind a PTY session ended. Returns the record it belonged to, if any.
    pub fn end_session_by_pty(
        &self,
        pty_session_id: &str,
        exit_code: Option<i64>,
    ) -> StoreResult<Option<String>> {
        self.end_session_by_pty_at(pty_session_id, exit_code, now_ms())
    }

    /// [`Self::end_session_by_pty`], with the moment the process ended as whoever saw it
    /// reports it — the daemon's clock for an exit kept in its spool overnight.
    pub fn end_session_by_pty_at(
        &self,
        pty_session_id: &str,
        exit_code: Option<i64>,
        ended_at: i64,
    ) -> StoreResult<Option<String>> {
        let conn = self.conn();
        let id: Option<String> = conn
            .query_row(
                "SELECT id FROM sessions WHERE pty_session_id = ? AND state = 'running'",
                [pty_session_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = &id {
            conn.execute(
                "UPDATE sessions SET state = 'ended', exit_code = ?, pty_session_id = NULL, ended_at = ?
                 WHERE id = ?",
                params![exit_code, ended_at, id],
            )?;
        }
        Ok(id)
    }

    /// Settle the rows that only *claim* to be running.
    ///
    /// `alive` is the PTY sessions the daemon is actually running — before the daemon, that was
    /// always empty and every row was cut short at startup. Now a conversation whose process is
    /// still there stays `running`, and comes back with its terminal when the app reopens.
    /// Returns how many rows were ended.
    pub fn end_interrupted_sessions(&self, alive: &[String]) -> StoreResult<usize> {
        let conn = self.conn();
        // Built rather than bound as a list: rusqlite has no array binding, and these ids are
        // ours (UUIDs from the host), never user input.
        let keep = alive
            .iter()
            .map(|id| format!("'{}'", id.replace('\'', "''")))
            .collect::<Vec<_>>()
            .join(",");
        Ok(conn.execute(
            &format!(
                "UPDATE sessions SET state = 'ended', exit_code = NULL, pty_session_id = NULL,
                                     ended_at = COALESCE(ended_at, ?)
                 WHERE state = 'running'
                   AND (pty_session_id IS NULL OR pty_session_id NOT IN ({keep}))"
            ),
            [now_ms()],
        )?)
    }

    pub fn remove_session(&self, id: &str) -> StoreResult<bool> {
        Ok(self
            .conn()
            .execute("DELETE FROM sessions WHERE id = ?", [id])?
            > 0)
    }

    /// Forget a project and its workspaces. Returns whether it existed.
    /// Take a project off the list. With `keep_history` it is only hidden, workspaces and
    /// sessions intact, until the same folder is opened again; without it the row goes, and
    /// its workspaces and sessions with it. Files on disk are never touched either way.
    pub fn remove_project(&self, id: &str, keep_history: bool) -> StoreResult<bool> {
        let conn = self.conn();
        let changed = if keep_history {
            conn.execute(
                "UPDATE projects SET removed = 1 WHERE id = ? AND removed = 0",
                [id],
            )?
        } else {
            conn.execute("DELETE FROM projects WHERE id = ?", [id])?
        };
        Ok(changed > 0)
    }

    /// Put projects in the given order. Ids not mentioned keep their relative order, after.
    pub fn reorder_projects(&self, ordered_ids: &[String]) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let count = i64::try_from(ordered_ids.len()).unwrap_or(i64::MAX);
        tx.execute("UPDATE projects SET sort_order = sort_order + ?", [count])?;
        for (index, id) in ordered_ids.iter().enumerate() {
            tx.execute(
                "UPDATE projects SET sort_order = ? WHERE id = ?",
                params![i64::try_from(index).unwrap_or(i64::MAX), id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn ui_state(&self) -> StoreResult<BTreeMap<String, String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT key, value FROM ui_state")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_ui_state(&self, key: &str, value: &str) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO ui_state (key, value) VALUES (?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    // --- outcomes --------------------------------------------------------------------------

    /// Write or refresh what an outcome describes, keeping everything already known about it: its
    /// label, its evidence, how it ended. The first snapshot creates the row.
    pub fn snapshot_outcome(&self, snapshot: &OutcomeSnapshot<'_>) -> StoreResult<()> {
        let OutcomeSnapshot {
            id,
            project_id,
            workspace_name,
            branch,
            base_branch,
            task,
            harnesses,
        } = *snapshot;
        let at = now_ms();
        self.conn().execute(
            "INSERT INTO workspace_outcomes (id, project_id, workspace_id, workspace_name, branch,
                                             base_branch, task, harnesses, began_at, created_at,
                                             updated_at)
             VALUES (?1, ?2, ?1, ?3, ?4, ?5, ?6, ?7,
                     (SELECT created_at FROM workspaces WHERE id = ?1), ?8, ?8)
             ON CONFLICT(id) DO UPDATE SET
                 workspace_name = excluded.workspace_name,
                 began_at = COALESCE(began_at, excluded.began_at),
                 branch = COALESCE(excluded.branch, branch),
                 base_branch = COALESCE(excluded.base_branch, base_branch),
                 task = COALESCE(excluded.task, task),
                 harnesses = CASE WHEN excluded.harnesses = '' THEN harnesses
                                  ELSE excluded.harnesses END,
                 updated_at = excluded.updated_at",
            params![
                id,
                project_id,
                workspace_name,
                branch,
                base_branch,
                task,
                harnesses,
                at
            ],
        )?;
        Ok(())
    }

    pub fn outcome(&self, id: &str) -> StoreResult<Option<OutcomeRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {OUTCOME_COLUMNS} FROM workspace_outcomes WHERE id = ?"
        ))?;
        Ok(stmt.query_row([id], outcome_from_row).optional()?)
    }

    /// A project's outcomes, or every project's with `None`; newest first.
    pub fn outcomes(&self, project_id: Option<&str>) -> StoreResult<Vec<OutcomeRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {OUTCOME_COLUMNS} FROM workspace_outcomes
             WHERE ?1 IS NULL OR project_id = ?1
             ORDER BY COALESCE(began_at, created_at) DESC, rowid DESC"
        ))?;
        let rows = stmt.query_map([project_id], outcome_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The user's word on an attempt, or `None` to take it back.
    pub fn label_outcome(&self, id: &str, label: Option<&str>) -> StoreResult<bool> {
        Ok(self.conn().execute(
            "UPDATE workspace_outcomes SET label = ?, labeled_at = CASE WHEN ? IS NULL THEN NULL
                                                                   ELSE ? END, updated_at = ?
             WHERE id = ?",
            params![label, label, now_ms(), now_ms(), id],
        )? > 0)
    }

    /// Git's evidence: the branch seen ahead of its base with this tip (its first time kept,
    /// its tip the latest), and — once — that tip found reachable from the base.
    pub fn outcome_git(&self, id: &str, ahead_tip: Option<&str>, merged: bool) -> StoreResult<()> {
        let at = now_ms();
        let conn = self.conn();
        if let Some(tip) = ahead_tip {
            conn.execute(
                "UPDATE workspace_outcomes SET ahead_at = COALESCE(ahead_at, ?), ahead_tip = ?
                 WHERE id = ?",
                params![at, tip, id],
            )?;
        }
        if merged {
            conn.execute(
                "UPDATE workspace_outcomes SET merged_at = COALESCE(merged_at, ?)
                 WHERE id = ? AND ahead_tip IS NOT NULL",
                params![at, id],
            )?;
        }
        Ok(())
    }

    /// The forge's evidence: the pull request whose head is the attempt's branch.
    pub fn outcome_pull_request(&self, id: &str, number: i64, state: &str) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE workspace_outcomes SET pr_number = ?, pr_state = ?, updated_at = ? WHERE id = ?",
            params![number, state, now_ms(), id],
        )?;
        Ok(())
    }

    /// How the workspace ended, once: archived or deleted. Restoring clears it.
    pub fn outcome_ended(&self, id: &str, ended: Option<&str>) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE workspace_outcomes SET ended = ?, ended_at = CASE WHEN ? IS NULL THEN NULL
                                                                 ELSE ? END WHERE id = ?",
            params![ended, ended, now_ms(), id],
        )?;
        Ok(())
    }

    // --- memory ----------------------------------------------------------------------------

    /// Write a new entry and its first history line, in one transaction. Returns its id.
    pub fn add_memory(&self, new: &NewMemory<'_>, action: &str) -> StoreResult<String> {
        let id = new_id();
        let at = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO memory_entries (id, project_id, text, state, author, harness_id,
                                         workspace_id, workspace_name, run_id, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                id,
                new.project_id,
                new.text,
                new.state,
                new.author,
                new.harness_id,
                new.workspace_id,
                new.workspace_name,
                new.run_id,
                at,
                at
            ],
        )?;
        tx.execute(
            "INSERT INTO memory_history (entry_id, at, action, by, previous_text)
             VALUES (?, ?, ?, ?, NULL)",
            params![id, at, action, new.author],
        )?;
        sync::queue_note(&tx, &id, None, at)?;
        tx.commit()?;
        Ok(id)
    }

    /// Add a candidate unless the same text is already in the project or the queue is full —
    /// all three decided in one immediate transaction, so proposals racing from separate
    /// processes cannot both pass the checks and then both insert.
    pub fn propose_memory(
        &self,
        new: &NewMemory<'_>,
        max_waiting: usize,
    ) -> StoreResult<MemoryInsert> {
        let at = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let known: Option<(String, String)> = tx
            .query_row(
                "SELECT id, state FROM memory_entries
                 WHERE project_id = ? AND text = ? COLLATE NOCASE LIMIT 1",
                params![new.project_id, new.text],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((id, state)) = known {
            return Ok(MemoryInsert::Known { id, state });
        }
        let waiting: i64 = tx.query_row(
            "SELECT COUNT(*) FROM memory_entries WHERE project_id = ? AND state = 'candidate'",
            [new.project_id],
            |r| r.get(0),
        )?;
        if usize::try_from(waiting).unwrap_or(usize::MAX) >= max_waiting {
            return Ok(MemoryInsert::Full);
        }
        let id = new_id();
        tx.execute(
            "INSERT INTO memory_entries (id, project_id, text, state, author, harness_id,
                                         workspace_id, workspace_name, run_id, created_at, updated_at)
             VALUES (?, ?, ?, 'candidate', ?, ?, ?, ?, ?, ?, ?)",
            params![
                id,
                new.project_id,
                new.text,
                new.author,
                new.harness_id,
                new.workspace_id,
                new.workspace_name,
                new.run_id,
                at,
                at
            ],
        )?;
        tx.execute(
            "INSERT INTO memory_history (entry_id, at, action, by, previous_text)
             VALUES (?, ?, 'proposed', ?, NULL)",
            params![id, at, new.author],
        )?;
        tx.commit()?;
        Ok(MemoryInsert::Added(id))
    }

    pub fn memory_entry(&self, id: &str) -> StoreResult<Option<MemoryRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {MEMORY_COLUMNS} FROM memory_entries WHERE id = ?"
        ))?;
        Ok(stmt.query_row([id], memory_from_row).optional()?)
    }

    /// A project's entries, oldest first.
    pub fn memory_entries(&self, project_id: &str) -> StoreResult<Vec<MemoryRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {MEMORY_COLUMNS} FROM memory_entries WHERE project_id = ?
             ORDER BY created_at, rowid"
        ))?;
        let rows = stmt.query_map([project_id], memory_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Change an entry's state and, optionally, its text, and write the history line for it.
    /// An edit keeps the text it replaced. A new text, or revoking, settles any conflict the
    /// entry has; the person saw both texts to do either.
    pub fn change_memory(
        &self,
        id: &str,
        state: &str,
        text: Option<&str>,
        action: &str,
    ) -> StoreResult<bool> {
        let at = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let previous: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT text, conflict_id FROM memory_entries WHERE id = ?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((previous, conflict)) = previous else {
            return Ok(false);
        };
        let settles = conflict.filter(|_| text.is_some() || state == "revoked");
        tx.execute(
            "UPDATE memory_entries SET state = ?, text = COALESCE(?, text), updated_at = ?
             WHERE id = ?",
            params![state, text, at, id],
        )?;
        if settles.is_some() {
            tx.execute(
                "UPDATE memory_entries SET conflict_id = NULL, conflict_text = NULL,
                     conflict_from = NULL, conflict_at = NULL
                 WHERE id = ?",
                [id],
            )?;
        }
        let replaced = text.filter(|t| *t != previous).map(|_| previous);
        tx.execute(
            "INSERT INTO memory_history (entry_id, at, action, by, previous_text)
             VALUES (?, ?, ?, 'user', ?)",
            params![id, at, action, replaced],
        )?;
        sync::queue_note(&tx, id, settles, at)?;
        tx.commit()?;
        Ok(true)
    }

    /// An entry's history, oldest first.
    pub fn memory_history(&self, id: &str) -> StoreResult<Vec<MemoryHistoryRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT at, action, by, previous_text FROM memory_history WHERE entry_id = ?
             ORDER BY seq",
        )?;
        let rows = stmt.query_map([id], |r| {
            Ok(MemoryHistoryRow {
                at: r.get(0)?,
                action: r.get(1)?,
                by: r.get(2)?,
                previous_text: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Whether a project's approved entries go into its agents' first messages. They do until
    /// the user says otherwise: a project with no row here has never been asked, and shares.
    pub fn memory_shared(&self, project_id: &str) -> StoreResult<bool> {
        let conn = self.conn();
        Ok(conn
            .query_row(
                "SELECT share FROM project_memory WHERE project_id = ?",
                [project_id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_none_or(|share| share != 0))
    }

    pub fn set_memory_shared(&self, project_id: &str, share: bool) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO project_memory (project_id, share) VALUES (?, ?)
             ON CONFLICT(project_id) DO UPDATE SET share = excluded.share",
            params![project_id, i64::from(share)],
        )?;
        Ok(())
    }

    /// Whether a project's agents may read each other's conversations: yes unless the user has
    /// turned it off. A project with no row here shares — the default since 2026-10-26; migration
    /// 0016 describes the first one, off.
    pub fn conversations_shared(&self, project_id: &str) -> StoreResult<bool> {
        let conn = self.conn();
        Ok(conn
            .query_row(
                "SELECT share FROM project_conversations WHERE project_id = ?",
                [project_id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_none_or(|share| share != 0))
    }

    pub fn set_conversations_shared(&self, project_id: &str, share: bool) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO project_conversations (project_id, share) VALUES (?, ?)
             ON CONFLICT(project_id) DO UPDATE SET share = excluded.share",
            params![project_id, i64::from(share)],
        )?;
        Ok(())
    }

    /// How many candidates wait in each project, for the counts on the project rows.
    pub fn memory_waiting(&self) -> StoreResult<BTreeMap<String, u32>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT project_id, COUNT(*) FROM memory_entries WHERE state = 'candidate'
             GROUP BY project_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // --- activity: runs, events, diagnostics --------------------------------------------------

    /// Record a run that is about to be spawned. Its PTY id arrives with [`Self::run_spawned`].
    pub fn add_run(&self, new: &NewRun<'_>) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO agent_runs (id, workspace_id, session_id, kind, harness_id,
                                     harness_session_id, launched_by, started_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                new.id,
                new.workspace_id,
                new.session_id,
                new.kind,
                new.harness_id,
                new.harness_session_id,
                new.launched_by,
                now_ms()
            ],
        )?;
        Ok(())
    }

    pub fn run(&self, id: &str) -> StoreResult<Option<RunRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {RUN_COLUMNS} FROM agent_runs WHERE id = ?"),
                [id],
                run_from_row,
            )
            .optional()?)
    }

    pub fn run_by_pty(&self, pty_session_id: &str) -> StoreResult<Option<RunRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {RUN_COLUMNS} FROM agent_runs WHERE pty_session_id = ?"),
                [pty_session_id],
                run_from_row,
            )
            .optional()?)
    }

    /// The newest run recorded under a harness's own session id, an open one first: the
    /// fallback key for a reported event whose environment did not name its run.
    pub fn run_by_harness_session(&self, harness_session_id: &str) -> StoreResult<Option<RunRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {RUN_COLUMNS} FROM agent_runs WHERE harness_session_id = ?
                     ORDER BY (ended_at IS NULL) DESC, started_at DESC, rowid DESC LIMIT 1"
                ),
                [harness_session_id],
                run_from_row,
            )
            .optional()?)
    }

    /// A harness's runs that are still going, or ended after `ended_after`: the ones whose
    /// own session files may still gain lines worth reading.
    pub fn live_runs(&self, harness_id: &str, ended_after: i64) -> StoreResult<Vec<RunRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {RUN_COLUMNS} FROM agent_runs
             WHERE harness_id = ? AND pty_session_id IS NOT NULL
               AND (ended_at IS NULL OR ended_at > ?)
             ORDER BY started_at DESC, rowid DESC"
        ))?;
        let rows = stmt.query_map(params![harness_id, ended_after], run_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// A workspace's runs, most recently started first.
    pub fn runs(&self, workspace_id: &str) -> StoreResult<Vec<RunRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {RUN_COLUMNS} FROM agent_runs WHERE workspace_id = ?
             ORDER BY started_at DESC, rowid DESC"
        ))?;
        let rows = stmt.query_map([workspace_id], run_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The ids an agent reported for a conversation in its events' `field` — Codex's
    /// `threadId`, the `sessionId` of Cursor and OpenCode — first reported first: what names its
    /// transcript. Only a conversation that was reporting has any.
    pub fn reported_ids(&self, session_id: &str, field: &str) -> StoreResult<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT json_extract(payload, ?2) AS reported FROM agent_events
             WHERE (session_id = ?1
                    OR run_id IN (SELECT id FROM agent_runs WHERE session_id = ?1))
               AND reported IS NOT NULL
             GROUP BY reported ORDER BY MIN(seq)",
        )?;
        let rows = stmt.query_map(params![session_id, format!("$.{field}")], |r| {
            r.get::<_, String>(0)
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The host has spawned the run's process.
    pub fn run_spawned(&self, id: &str, pty_session_id: &str) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE agent_runs SET pty_session_id = ? WHERE id = ?",
            params![pty_session_id, id],
        )?;
        Ok(())
    }

    /// The run now has a session record: a harness conversation's row is written after its
    /// process is up, so the link is made afterwards. Events already written for the run are
    /// linked too.
    pub fn link_run_session(&self, run_id: &str, session_id: &str) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE agent_runs SET session_id = ? WHERE id = ?",
            params![session_id, run_id],
        )?;
        tx.execute(
            "UPDATE agent_events SET session_id = ? WHERE run_id = ? AND session_id IS NULL",
            params![session_id, run_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// End a run, once. Returns false when it had already ended (or does not exist).
    pub fn end_run(&self, id: &str, exit_code: Option<i64>, end_reason: &str) -> StoreResult<bool> {
        Ok(self.conn().execute(
            "UPDATE agent_runs SET ended_at = ?, exit_code = ?, end_reason = ?
             WHERE id = ? AND ended_at IS NULL",
            params![now_ms(), exit_code, end_reason, id],
        )? > 0)
    }

    /// End the run behind a PTY session, once, at `ended_at` — the reporter's clock, not this
    /// one's. Returns the run it was, if it was still open.
    pub fn end_run_by_pty(
        &self,
        pty_session_id: &str,
        exit_code: Option<i64>,
        end_reason: &str,
        ended_at: i64,
    ) -> StoreResult<Option<RunRow>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let open = tx
            .query_row(
                &format!(
                    "SELECT {RUN_COLUMNS} FROM agent_runs
                     WHERE pty_session_id = ? AND ended_at IS NULL"
                ),
                [pty_session_id],
                run_from_row,
            )
            .optional()?;
        if let Some(run) = &open {
            tx.execute(
                "UPDATE agent_runs SET ended_at = ?, exit_code = ?, end_reason = ? WHERE id = ?",
                params![ended_at, exit_code, end_reason, run.id],
            )?;
        }
        tx.commit()?;
        Ok(open)
    }

    /// End the runs whose process is not among `alive` — the PTY sessions the daemon is
    /// actually running — as interrupted, and return them so their exits can be recorded.
    ///
    /// A run that never got a PTY id is only counted once it is older than `pending_grace_ms`:
    /// another client may be between writing the row and spawning right now.
    pub fn end_interrupted_runs(
        &self,
        alive: &[String],
        pending_grace_ms: i64,
    ) -> StoreResult<Vec<RunRow>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let keep = alive
            .iter()
            .map(|id| format!("'{}'", id.replace('\'', "''")))
            .collect::<Vec<_>>()
            .join(",");
        let now = now_ms();
        let gone: Vec<RunRow> = {
            let mut stmt = tx.prepare(&format!(
                "SELECT {RUN_COLUMNS} FROM agent_runs
                 WHERE ended_at IS NULL
                   AND ((pty_session_id IS NULL AND started_at < ?)
                        OR (pty_session_id IS NOT NULL AND pty_session_id NOT IN ({keep})))"
            ))?;
            let rows = stmt.query_map([now - pending_grace_ms], run_from_row)?;
            rows.collect::<Result<_, _>>()?
        };
        for run in &gone {
            tx.execute(
                "UPDATE agent_runs SET ended_at = ?, exit_code = NULL, end_reason = 'interrupted'
                 WHERE id = ?",
                params![now, run.id],
            )?;
        }
        tx.commit()?;
        Ok(gone)
    }

    /// Record an event. Returns false when its source key had been seen before: the same fact
    /// delivered twice is one row.
    pub fn add_event(&self, new: &NewEvent<'_>) -> StoreResult<bool> {
        Ok(self.conn().execute(
            "INSERT OR IGNORE INTO agent_events
                 (id, schema_version, workspace_id, session_id, run_id, occurred_at, received_at,
                  kind, producer, method, fidelity, source_key, privacy_class, payload)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                new.id,
                i64::from(new.schema_version),
                new.workspace_id,
                new.session_id,
                new.run_id,
                new.occurred_at,
                now_ms(),
                new.kind,
                new.producer,
                new.method,
                new.fidelity,
                new.source_key,
                new.privacy_class,
                new.payload
            ],
        )? > 0)
    }

    /// A page of a workspace's events, newest first: those with a sequence number below
    /// `before`, at most `limit` of them. `None` starts from the newest.
    pub fn events(
        &self,
        workspace_id: &str,
        before: Option<i64>,
        limit: usize,
    ) -> StoreResult<Vec<EventRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {EVENT_COLUMNS} FROM agent_events
             WHERE workspace_id = ?1 AND seq < ?2 ORDER BY seq DESC LIMIT ?3"
        ))?;
        let rows = stmt.query_map(
            params![
                workspace_id,
                before.unwrap_or(i64::MAX),
                i64::try_from(limit).unwrap_or(i64::MAX)
            ],
            event_from_row,
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Up to `limit` of a workspace's events of one privacy class, optionally one session's, on
    /// one side of a sequence number — oldest first whichever side. For readers that page in
    /// both directions; the timeline uses [`Store::events`].
    pub fn events_window(
        &self,
        filter: &EventFilter<'_>,
        bound: EventBound,
        limit: usize,
    ) -> StoreResult<Vec<EventRow>> {
        let (condition, order, seq) = match bound {
            EventBound::Newest => ("seq < ?4", "DESC", i64::MAX),
            EventBound::Before(seq) => ("seq < ?4", "DESC", seq),
            EventBound::After(seq) => ("seq > ?4", "ASC", seq),
        };
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {EVENT_COLUMNS} FROM agent_events
             WHERE workspace_id IN (SELECT value FROM json_each(?1)) AND privacy_class = ?2
               AND (?3 IS NULL OR session_id = ?3) AND {condition}
             ORDER BY seq {order} LIMIT ?5"
        ))?;
        let rows = stmt.query_map(
            params![
                id_list(filter.workspace_ids),
                filter.privacy_class,
                filter.session_id,
                seq,
                i64::try_from(limit).unwrap_or(i64::MAX)
            ],
            event_from_row,
        )?;
        let mut rows: Vec<EventRow> = rows.collect::<Result<_, _>>()?;
        if order == "DESC" {
            rows.reverse();
        }
        Ok(rows)
    }

    /// The sequence number of the newest event kept, of any workspace or class.
    pub fn newest_event_seq(&self) -> StoreResult<Option<i64>> {
        Ok(self
            .conn()
            .query_row("SELECT MAX(seq) FROM agent_events", [], |row| row.get(0))?)
    }

    /// Whether the event at `seq` is still kept and matches `filter`.
    pub fn event_matches(&self, filter: &EventFilter<'_>, seq: i64) -> StoreResult<bool> {
        Ok(self
            .conn()
            .query_row(
                "SELECT 1 FROM agent_events
                 WHERE seq = ?1 AND workspace_id IN (SELECT value FROM json_each(?2))
                   AND privacy_class = ?3 AND (?4 IS NULL OR session_id = ?4)",
                params![
                    seq,
                    id_list(filter.workspace_ids),
                    filter.privacy_class,
                    filter.session_id
                ],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// When the agent in a terminal last reported a finished turn, for harnesses that report
    /// turns: surer than any quiet.
    pub fn turn_completed_at(&self, pty_id: &str) -> StoreResult<Option<i64>> {
        let Some(run) = self.run_by_pty(pty_id)? else {
            return Ok(None);
        };
        Ok(self
            .events_of_kinds(&run.workspace_id, &["turn.completed"])?
            .into_iter()
            .filter(|event| event.run_id.as_deref() == Some(run.id.as_str()))
            .map(|event| event.received_at)
            .max())
    }

    /// A workspace's events of the given kinds, oldest first. For a join that reads one or
    /// two kinds out of everything a busy workspace recorded, without paging through the rest.
    pub fn events_of_kinds(
        &self,
        workspace_id: &str,
        kinds: &[&str],
    ) -> StoreResult<Vec<EventRow>> {
        if kinds.is_empty() {
            return Ok(vec![]);
        }
        let conn = self.conn();
        let marks = kinds.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let mut stmt = conn.prepare(&format!(
            "SELECT {EVENT_COLUMNS} FROM agent_events
             WHERE workspace_id = ? AND kind IN ({marks}) ORDER BY seq"
        ))?;
        let params = std::iter::once(workspace_id).chain(kinds.iter().copied());
        let rows = stmt.query_map(rusqlite::params_from_iter(params), event_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The newest of one session's events of the given kinds. Scoped by workspace too, so the
    /// timeline index does the narrowing.
    pub fn latest_session_event_of_kinds(
        &self,
        workspace_id: &str,
        session_id: &str,
        kinds: &[&str],
    ) -> StoreResult<Option<EventRow>> {
        if kinds.is_empty() {
            return Ok(None);
        }
        let conn = self.conn();
        let marks = kinds.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let mut stmt = conn.prepare(&format!(
            "SELECT {EVENT_COLUMNS} FROM agent_events
             WHERE workspace_id = ? AND session_id = ? AND kind IN ({marks})
             ORDER BY occurred_at DESC, seq DESC LIMIT 1"
        ))?;
        let params = [workspace_id, session_id]
            .into_iter()
            .chain(kinds.iter().copied());
        let mut rows = stmt.query_map(rusqlite::params_from_iter(params), event_from_row)?;
        Ok(rows.next().transpose()?)
    }

    /// Which of a workspace's runs have events from somewhere other than Yardsort's own
    /// lifecycle, and through which method: one `(run id, method)` per pair, in first-seen
    /// order. What a run was asked to report survives here after its start event is gone.
    pub fn native_methods_by_run(&self, workspace_id: &str) -> StoreResult<Vec<(String, String)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT run_id, method, MIN(seq) AS first FROM agent_events
             WHERE workspace_id = ? AND run_id IS NOT NULL AND producer <> 'yardsort'
             GROUP BY run_id, method ORDER BY first",
        )?;
        let rows = stmt.query_map([workspace_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every event, oldest first — one workspace's, or all of them. For export.
    pub fn all_events(&self, workspace_id: Option<&str>) -> StoreResult<Vec<EventRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {EVENT_COLUMNS} FROM agent_events
             WHERE ?1 IS NULL OR workspace_id = ?1 ORDER BY seq"
        ))?;
        let rows = stmt.query_map([workspace_id], event_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// How many events and runs there are.
    pub fn activity_counts(&self) -> StoreResult<(i64, i64)> {
        let conn = self.conn();
        let events = conn.query_row("SELECT COUNT(*) FROM agent_events", [], |r| r.get(0))?;
        let runs = conn.query_row("SELECT COUNT(*) FROM agent_runs", [], |r| r.get(0))?;
        Ok((events, runs))
    }

    /// Keep activity bounded: drop events older than `older_than_ms`, then the oldest beyond
    /// `max_rows`. Runs left without events go too, unless they are still open. Returns how
    /// many events went.
    pub fn prune_activity(&self, max_rows: usize, older_than_ms: i64) -> StoreResult<usize> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let mut removed = tx.execute(
            "DELETE FROM agent_events WHERE received_at < ?",
            [now_ms() - older_than_ms],
        )?;
        removed += tx.execute(
            "DELETE FROM agent_events WHERE seq <= (
                 SELECT seq FROM agent_events ORDER BY seq DESC LIMIT 1 OFFSET ?)",
            [i64::try_from(max_rows).unwrap_or(i64::MAX)],
        )?;
        tx.execute(
            "DELETE FROM agent_runs WHERE ended_at IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM agent_events WHERE run_id = agent_runs.id)",
            [],
        )?;
        tx.commit()?;
        Ok(removed)
    }

    /// Forget recorded activity — one workspace's, or everything. Runs still open keep their
    /// row so their exit can still be matched; everything else goes.
    pub fn clear_activity(&self, workspace_id: Option<&str>) -> StoreResult<usize> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let removed = tx.execute(
            "DELETE FROM agent_events WHERE ?1 IS NULL OR workspace_id = ?1",
            [workspace_id],
        )?;
        tx.execute(
            "DELETE FROM agent_runs WHERE ended_at IS NOT NULL
               AND (?1 IS NULL OR workspace_id = ?1)",
            [workspace_id],
        )?;
        tx.commit()?;
        Ok(removed)
    }

    /// Count one more occurrence of `name`, keeping the latest detail.
    pub fn bump_diagnostic(&self, name: &str, detail: Option<&str>) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO agent_event_diagnostics (name, count, last_at, last_detail)
             VALUES (?1, 1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET count = count + 1, last_at = excluded.last_at,
                 last_detail = COALESCE(excluded.last_detail, last_detail)",
            params![name, now_ms(), detail],
        )?;
        Ok(())
    }

    pub fn diagnostics(&self) -> StoreResult<Vec<DiagnosticRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT name, count, last_at, last_detail FROM agent_event_diagnostics ORDER BY name",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(DiagnosticRow {
                name: row.get(0)?,
                count: row.get(1)?,
                last_at: row.get(2)?,
                last_detail: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Move a session's start, first and latest, for tests of what is read by time.
    #[cfg(test)]
    pub fn set_session_started(&self, id: &str, at: i64) {
        self.conn()
            .execute(
                "UPDATE sessions SET started_at = ?1, began_at = ?1 WHERE id = ?2",
                params![at, id],
            )
            .unwrap();
    }

    /// Make every activity write fail from here on, for tests of what happens then. The
    /// diagnostics table stays, so the failure can still be counted.
    #[cfg(any(test, feature = "testing"))]
    pub fn break_activity_tables(&self) {
        self.conn()
            .execute_batch("DROP TABLE agent_events; DROP TABLE agent_runs;")
            .unwrap();
    }

    // --- workflow runs --------------------------------------------------------------------

    /// Queue a run and its steps, unless this workflow is already queued or running in this
    /// workspace. One transaction, and a unique index behind it, so two processes cannot both.
    pub fn queue_workflow_run(&self, new: &NewWorkflowRun<'_>) -> StoreResult<Queued> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let running: Option<String> = tx
            .query_row(
                "SELECT id FROM workflow_runs WHERE workflow_id = ? AND workspace_id = ?
                   AND status IN ('queued', 'running')",
                params![new.workflow_id, new.workspace_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = running {
            return Ok(Queued::AlreadyRunning(id));
        }
        let now = now_ms();
        tx.execute(
            "INSERT INTO workflow_runs (id, workflow_id, workflow_name, definition, project_id,
                                        workspace_id, workspace_name, inputs, status,
                                        requested_by, created_at, context)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'queued', ?, ?, ?)",
            params![
                new.id,
                new.workflow_id,
                new.workflow_name,
                new.definition,
                new.project_id,
                new.workspace_id,
                new.workspace_name,
                new.inputs,
                new.requested_by,
                now,
                new.context
            ],
        )?;
        for (position, (step_id, action)) in new.steps.iter().enumerate() {
            tx.execute(
                "INSERT INTO workflow_step_runs (run_id, step_id, position, action, status)
                 VALUES (?, ?, ?, ?, 'pending')",
                params![new.id, step_id, position as i64, action],
            )?;
        }
        tx.commit()?;
        Ok(Queued::Queued)
    }

    pub fn workflow_run(&self, id: &str) -> StoreResult<Option<WorkflowRunRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {WORKFLOW_RUN_COLUMNS} FROM workflow_runs WHERE id = ?"),
                [id],
                workflow_run_from_row,
            )
            .optional()?)
    }

    /// Runs, newest first: all of them, or one workspace's.
    pub fn workflow_runs(
        &self,
        workspace_id: Option<&str>,
        limit: usize,
    ) -> StoreResult<Vec<WorkflowRunRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {WORKFLOW_RUN_COLUMNS} FROM workflow_runs
             WHERE ?1 IS NULL OR workspace_id = ?1
             ORDER BY created_at DESC, rowid DESC LIMIT ?2"
        ))?;
        let rows = stmt.query_map(
            params![workspace_id, i64::try_from(limit).unwrap_or(i64::MAX)],
            workflow_run_from_row,
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// One workflow's runs, newest first, at most `limit` of them: the workflow's own history,
    /// however many runs other workflows have had since.
    pub fn workflow_runs_of(
        &self,
        workflow_id: &str,
        limit: usize,
    ) -> StoreResult<Vec<WorkflowRunRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {WORKFLOW_RUN_COLUMNS} FROM workflow_runs
             WHERE workflow_id = ?1
             ORDER BY created_at DESC, rowid DESC LIMIT ?2"
        ))?;
        let rows = stmt.query_map(
            params![workflow_id, i64::try_from(limit).unwrap_or(i64::MAX)],
            workflow_run_from_row,
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every run in a project asked for at or after `since`, newest first.
    pub fn workflow_runs_in_project_since(
        &self,
        project_id: &str,
        since: i64,
    ) -> StoreResult<Vec<WorkflowRunRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {WORKFLOW_RUN_COLUMNS} FROM workflow_runs
             WHERE project_id = ?1 AND created_at >= ?2
             ORDER BY created_at DESC, rowid DESC"
        ))?;
        let rows = stmt.query_map(params![project_id, since], workflow_run_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Record, or bring up to date, a pull request a run made in its own repository.
    pub fn record_run_pull_request(&self, row: &RunPullRequestRow) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO workflow_run_pull_requests
                 (run_id, number, url, title, state, draft, opened_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (run_id, number) DO UPDATE SET
                 url = excluded.url, title = excluded.title, state = excluded.state,
                 draft = excluded.draft",
            params![
                row.run_id,
                row.number,
                row.url,
                row.title,
                row.state,
                row.draft,
                row.opened_at
            ],
        )?;
        Ok(())
    }

    /// The pull requests a run made in its own repository, oldest first.
    pub fn run_pull_requests(&self, run_id: &str) -> StoreResult<Vec<RunPullRequestRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT run_id, number, url, title, state, draft, opened_at
             FROM workflow_run_pull_requests WHERE run_id = ? ORDER BY opened_at, number",
        )?;
        let rows = stmt.query_map([run_id], |row| {
            Ok(RunPullRequestRow {
                run_id: row.get(0)?,
                number: row.get(1)?,
                url: row.get(2)?,
                title: row.get(3)?,
                state: row.get(4)?,
                draft: row.get(5)?,
                opened_at: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Running runs only. A question is matched against these, not against ended runs.
    pub fn running_workflow_runs(&self) -> StoreResult<Vec<WorkflowRunRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {WORKFLOW_RUN_COLUMNS} FROM workflow_runs
             WHERE status = 'running' ORDER BY created_at, rowid"
        ))?;
        let rows = stmt.query_map([], workflow_run_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Queued and running runs, oldest first: what the driver has to move on.
    pub fn active_workflow_runs(&self) -> StoreResult<Vec<WorkflowRunRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {WORKFLOW_RUN_COLUMNS} FROM workflow_runs
             WHERE status IN ('queued', 'running') ORDER BY created_at, rowid"
        ))?;
        let rows = stmt.query_map([], workflow_run_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// A run's steps in file order.
    pub fn workflow_steps(&self, run_id: &str) -> StoreResult<Vec<WorkflowStepRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT run_id, step_id, position, action, status, started_at, ended_at, outputs,
                    note, outcome, attempts
             FROM workflow_step_runs WHERE run_id = ? ORDER BY position",
        )?;
        let rows = stmt.query_map([run_id], |row| {
            Ok(WorkflowStepRow {
                run_id: row.get(0)?,
                step_id: row.get(1)?,
                position: row.get(2)?,
                action: row.get(3)?,
                status: row.get(4)?,
                started_at: row.get(5)?,
                ended_at: row.get(6)?,
                outputs: row.get(7)?,
                note: row.get(8)?,
                outcome: row.get(9)?,
                attempts: u32::try_from(row.get::<_, i64>(10)?).unwrap_or(0),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The named documents a run has handed on, by name.
    pub fn workflow_artifacts(&self, run_id: &str) -> StoreResult<Vec<WorkflowArtifactRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT run_id, name, step_id, source, detail, body, truncated, updated_at, attempt
             FROM workflow_artifacts WHERE run_id = ? ORDER BY name",
        )?;
        let rows = stmt.query_map([run_id], |row| {
            Ok(WorkflowArtifactRow {
                run_id: row.get(0)?,
                name: row.get(1)?,
                step_id: row.get(2)?,
                source: row.get(3)?,
                detail: row.get(4)?,
                body: row.get(5)?,
                truncated: row.get::<_, i64>(6)? != 0,
                updated_at: row.get(7)?,
                attempt: u32::try_from(row.get::<_, i64>(8)?).unwrap_or(1),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Replace every artifact `step_id` left on this run. One transaction, so a failure keeps
    /// the previous bodies. A name this step no longer leaves is removed. A later read sees
    /// these bodies and no older one from the same step.
    pub fn replace_step_artifacts(
        &self,
        run_id: &str,
        step_id: &str,
        artifacts: &[NewWorkflowArtifact],
    ) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let now = now_ms();
        let attempt = attempt_of(&tx, run_id, step_id)?;
        archive_step_artifacts(&tx, run_id, step_id)?;
        tx.execute(
            "DELETE FROM workflow_artifacts WHERE run_id = ? AND step_id = ?",
            params![run_id, step_id],
        )?;
        for artifact in artifacts {
            tx.execute(
                "INSERT INTO workflow_artifacts
                 (run_id, name, step_id, source, detail, body, truncated, updated_at, attempt)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    run_id,
                    artifact.name,
                    step_id,
                    artifact.source,
                    artifact.detail,
                    artifact.body,
                    i64::from(artifact.truncated),
                    now,
                    attempt,
                ],
            )?;
            keep_artifact_version(
                &tx,
                run_id,
                &artifact.name,
                attempt,
                step_id,
                &artifact.source,
                artifact.detail.as_deref(),
                &artifact.body,
                artifact.truncated,
                now,
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Insert or replace one artifact. Used when a step fails and still leaves a decision, which
    /// is not the success path that replaces every artifact the step produced.
    pub fn upsert_workflow_artifact(
        &self,
        run_id: &str,
        step_id: &str,
        artifact: &NewWorkflowArtifact,
    ) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let now = now_ms();
        let attempt = attempt_of(&tx, run_id, step_id)?;
        archive_named_artifact(&tx, run_id, &artifact.name)?;
        tx.execute(
            "INSERT INTO workflow_artifacts
             (run_id, name, step_id, source, detail, body, truncated, updated_at, attempt)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(run_id, name) DO UPDATE SET
               step_id = excluded.step_id,
               source = excluded.source,
               detail = excluded.detail,
               body = excluded.body,
               truncated = excluded.truncated,
               updated_at = excluded.updated_at,
               attempt = excluded.attempt",
            params![
                run_id,
                artifact.name,
                step_id,
                artifact.source,
                artifact.detail,
                artifact.body,
                i64::from(artifact.truncated),
                now,
                attempt,
            ],
        )?;
        keep_artifact_version(
            &tx,
            run_id,
            &artifact.name,
            attempt,
            step_id,
            &artifact.source,
            artifact.detail.as_deref(),
            &artifact.body,
            artifact.truncated,
            now,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The decision stored for one step, if a person has recorded one.
    /// Decisions a rewind removed, oldest attempt first. The live decision is
    /// [`Self::workflow_approval`].
    #[cfg(test)]
    pub(crate) fn archived_approvals(
        &self,
        run_id: &str,
        step_id: &str,
    ) -> StoreResult<Vec<WorkflowApproval>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT decision, feedback, actor, decided_at
             FROM workflow_approval_history
             WHERE run_id = ?1 AND step_id = ?2
             ORDER BY attempt",
        )?;
        let rows = stmt.query_map(params![run_id, step_id], |row| {
            Ok(WorkflowApproval {
                decision: row.get(0)?,
                feedback: row.get(1)?,
                actor: row.get(2)?,
                decided_at: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn workflow_approval(
        &self,
        run_id: &str,
        step_id: &str,
    ) -> StoreResult<Option<WorkflowApproval>> {
        let conn = self.conn();
        let found = conn
            .query_row(
                "SELECT decision, feedback, actor, decided_at
                 FROM workflow_approval_decisions
                 WHERE run_id = ?1 AND step_id = ?2 AND decision IS NOT NULL",
                params![run_id, step_id],
                |row| {
                    Ok(WorkflowApproval {
                        decision: row.get(0)?,
                        feedback: row.get(1)?,
                        actor: row.get(2)?,
                        decided_at: row.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(found)
    }

    /// Drop a step's decision. A step that starts again calls this, so a later revision can be
    /// decided once more. A missing row is not an error.
    pub fn clear_workflow_approval(&self, run_id: &str, step_id: &str) -> StoreResult<()> {
        self.conn().execute(
            "DELETE FROM workflow_approval_decisions WHERE run_id = ?1 AND step_id = ?2",
            params![run_id, step_id],
        )?;
        Ok(())
    }

    /// Record a person's decision. The row is written only while the run is running, the step
    /// is an approval, and it is waiting. A second decision does not replace the first. The
    /// engine reads the row on a later tick. Nothing here moves the step.
    ///
    /// `code` is what a terminal presented. `None` is the desktop window, and only
    /// `workflow::waits::decide_in_window` passes that. A terminal with no issued
    /// code, a wrong code, a round count this build will not run, or five wrong codes
    /// already, is refused. The slow check runs before the write transaction. The write
    /// then checks that the attempt count, the code hash, and the decision are still
    /// what the check saw. A code replaced while the hash runs is not accepted.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_workflow_approval(
        &self,
        run_id: &str,
        step_id: &str,
        decision: &str,
        feedback: Option<&str>,
        actor: &str,
        code: Option<&str>,
    ) -> StoreResult<ApprovalWrite> {
        self.record_approval(run_id, step_id, decision, feedback, actor, code, None)
    }

    /// The same write as [`Self::record_workflow_approval`], from a signed-in phone.
    /// `stamp` is stored in the same transaction as the decision, so a retry of that id
    /// returns this outcome and does not apply again.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_phone_approval(
        &self,
        run_id: &str,
        step_id: &str,
        decision: &str,
        feedback: Option<&str>,
        actor: &str,
        code: &str,
        stamp: &PhoneStamp,
    ) -> StoreResult<ApprovalWrite> {
        self.record_approval(
            run_id,
            step_id,
            decision,
            feedback,
            actor,
            Some(code),
            Some(stamp),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn record_approval(
        &self,
        run_id: &str,
        step_id: &str,
        decision: &str,
        feedback: Option<&str>,
        actor: &str,
        code: Option<&str>,
        stamp: Option<&PhoneStamp>,
    ) -> StoreResult<ApprovalWrite> {
        if let Some(prior) = self.phone_outcome(stamp)? {
            return Ok(prior);
        }
        if !matches!(decision, "approved" | "rejected" | "changes_requested") {
            return self.note_phone(stamp, run_id, step_id, ApprovalWrite::NotADecision);
        }
        let (body, _) = crate::workflow::artifact::cap(feedback.unwrap_or(""));
        let feedback = {
            let trimmed = body.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        };
        if decision == "changes_requested" && feedback.is_none() {
            return self.note_phone(stamp, run_id, step_id, ApprovalWrite::FeedbackRequired);
        }
        let actor = crate::workflow::artifact::actor_name(actor);
        if let Some(stamp) = stamp {
            let matches = {
                let conn = self.conn();
                generation_matches(&conn, stamp, run_id, step_id)?
            };
            if !matches {
                return self.note_phone(Some(stamp), run_id, step_id, ApprovalWrite::Stale);
            }
        }
        // Hash outside the write. A wrong code is counted in its own short transaction.
        let expected = if let Some(code) = code {
            match self.check_presented_code(run_id, step_id, code, stamp)? {
                Ok(checked) => Some(checked),
                Err(refusal) => {
                    return self.note_phone(stamp, run_id, step_id, refusal);
                }
            }
        } else {
            None
        };
        // A restart can replace the code while the slow check above is hashing.
        // The write below matches the hash that check saw, so the new code is not accepted.
        #[cfg(test)]
        run_code_check_hook();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if let Some(stamp) = stamp {
            if let Some((prior, fingerprint)) = remote_prior(&tx, stamp)? {
                return Ok(if fingerprint == stamp.fingerprint {
                    approval_from_stored(&prior)
                } else {
                    ApprovalWrite::Conflict
                });
            }
            if !generation_matches(&tx, stamp, run_id, step_id)? {
                return close_approval(
                    tx,
                    Some(stamp),
                    run_id,
                    step_id,
                    ApprovalWrite::Stale,
                    false,
                );
            }
        }
        let run: Option<(String,)> = tx
            .query_row(
                "SELECT status FROM workflow_runs WHERE id = ?1",
                [run_id],
                |row| Ok((row.get(0)?,)),
            )
            .optional()?;
        let Some((status,)) = run else {
            return close_approval(tx, stamp, run_id, step_id, ApprovalWrite::MissingRun, false);
        };
        if status != "running" {
            return close_approval(
                tx,
                stamp,
                run_id,
                step_id,
                ApprovalWrite::RunEnded { status },
                false,
            );
        }
        let step: Option<(String, String)> = tx
            .query_row(
                "SELECT action, status FROM workflow_step_runs WHERE run_id = ?1 AND step_id = ?2",
                params![run_id, step_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((action, step_status)) = step else {
            return close_approval(
                tx,
                stamp,
                run_id,
                step_id,
                ApprovalWrite::MissingStep,
                false,
            );
        };
        if action != "approve" {
            return close_approval(
                tx,
                stamp,
                run_id,
                step_id,
                ApprovalWrite::NotAnApproval,
                false,
            );
        }
        if step_status != "waiting" {
            return close_approval(tx, stamp, run_id, step_id, ApprovalWrite::NotWaiting, false);
        }
        let existing = approval_challenge(&tx, run_id, step_id)?;
        if existing.as_ref().is_some_and(|row| row.decision.is_some()) {
            return close_approval(
                tx,
                stamp,
                run_id,
                step_id,
                ApprovalWrite::AlreadyDecided,
                false,
            );
        }
        if let Some(expected) = expected.as_ref() {
            let Some(row) = existing.as_ref() else {
                return close_approval(tx, stamp, run_id, step_id, ApprovalWrite::NoCode, false);
            };
            if row.attempts != expected.attempts {
                let outcome = if row.attempts >= crate::workflow::code::ATTEMPT_LIMIT {
                    ApprovalWrite::CodeLocked
                } else {
                    ApprovalWrite::WrongCode
                };
                return close_approval(tx, stamp, run_id, step_id, outcome, false);
            }
        }
        let now = now_ms();
        let device_id = stamp.map(|item| item.device_id.as_str());
        let remote_key = stamp.map(|item| item.key.as_str());
        let written = if let Some(expected) = expected.as_ref() {
            tx.execute(
                "UPDATE workflow_approval_decisions
                 SET decision = ?3, feedback = ?4, actor = ?5, decided_at = ?6,
                     device_id = ?9, remote_key = ?10
                 WHERE run_id = ?1 AND step_id = ?2 AND decision IS NULL
                   AND attempts = ?7 AND code_hash = ?8",
                params![
                    run_id,
                    step_id,
                    decision,
                    feedback,
                    actor,
                    now,
                    expected.attempts,
                    expected.hash,
                    device_id,
                    remote_key,
                ],
            )?
        } else if existing.is_some() {
            tx.execute(
                "UPDATE workflow_approval_decisions
                 SET decision = ?3, feedback = ?4, actor = ?5, decided_at = ?6
                 WHERE run_id = ?1 AND step_id = ?2 AND decision IS NULL",
                params![run_id, step_id, decision, feedback, actor, now],
            )?
        } else {
            tx.execute(
                "INSERT INTO workflow_approval_decisions
                 (run_id, step_id, decision, feedback, actor, decided_at, code_salt, code_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, X'', X'')",
                params![run_id, step_id, decision, feedback, actor, now],
            )?
        };
        if written == 0 {
            let again = approval_challenge(&tx, run_id, step_id)?;
            let outcome = if again.as_ref().is_some_and(|row| row.decision.is_some()) {
                ApprovalWrite::AlreadyDecided
            } else if again
                .as_ref()
                .is_some_and(|row| row.attempts >= crate::workflow::code::ATTEMPT_LIMIT)
            {
                ApprovalWrite::CodeLocked
            } else if expected.is_some() {
                // The code was replaced, or the attempt count moved, after the check.
                ApprovalWrite::WrongCode
            } else {
                ApprovalWrite::AlreadyDecided
            };
            return close_approval(tx, stamp, run_id, step_id, outcome, false);
        }
        close_approval(tx, stamp, run_id, step_id, ApprovalWrite::Recorded, true)
    }

    /// Record a decision from a terminal or a remote caller. The code is required.
    #[allow(clippy::too_many_arguments)]
    pub fn record_terminal_approval(
        &self,
        run_id: &str,
        step_id: &str,
        decision: &str,
        feedback: Option<&str>,
        actor: &str,
        code: &str,
    ) -> StoreResult<ApprovalWrite> {
        self.record_workflow_approval(run_id, step_id, decision, feedback, actor, Some(code))
    }

    /// Check a presented code before any decision is written. A wrong code increments the
    /// attempt count in its own transaction, and only while that count is still what was read.
    /// The hash returned is the one that matched, so the later write can refuse a code a
    /// restart replaced while this check was hashing.
    fn check_presented_code(
        &self,
        run_id: &str,
        step_id: &str,
        code: &str,
        stamp: Option<&PhoneStamp>,
    ) -> StoreResult<Result<CheckedCode, ApprovalWrite>> {
        let Some(row) = approval_challenge(&self.conn(), run_id, step_id)? else {
            return Ok(Err(ApprovalWrite::NoCode));
        };
        if row.decision.is_some() {
            return Ok(Err(ApprovalWrite::AlreadyDecided));
        }
        if row.attempts >= crate::workflow::code::ATTEMPT_LIMIT {
            return Ok(Err(ApprovalWrite::CodeLocked));
        }
        let Some(rounds) = u32::try_from(row.rounds)
            .ok()
            .filter(|&count| crate::workflow::code::known_rounds(count))
        else {
            return Ok(Err(ApprovalWrite::CodeUnusable));
        };
        if !crate::workflow::code::matches(code, &row.salt, &row.hash, rounds) {
            return Ok(Err(self.note_wrong_code(
                run_id,
                step_id,
                row.attempts,
                stamp,
            )?));
        }
        Ok(Ok(CheckedCode {
            attempts: row.attempts,
            hash: row.hash,
        }))
    }

    /// Count one wrong code, unless the row changed since it was read.
    fn note_wrong_code(
        &self,
        run_id: &str,
        step_id: &str,
        seen: i64,
        stamp: Option<&PhoneStamp>,
    ) -> StoreResult<ApprovalWrite> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if let Some(stamp) = stamp {
            if let Some((prior, fingerprint)) = remote_prior(&tx, stamp)? {
                return Ok(if fingerprint == stamp.fingerprint {
                    approval_from_stored(&prior)
                } else {
                    ApprovalWrite::Conflict
                });
            }
            if !generation_matches(&tx, stamp, run_id, step_id)? {
                return close_approval(
                    tx,
                    Some(stamp),
                    run_id,
                    step_id,
                    ApprovalWrite::Stale,
                    false,
                );
            }
        }
        let Some(row) = approval_challenge(&tx, run_id, step_id)? else {
            return close_approval(tx, stamp, run_id, step_id, ApprovalWrite::NoCode, false);
        };
        if row.decision.is_some() {
            return close_approval(
                tx,
                stamp,
                run_id,
                step_id,
                ApprovalWrite::AlreadyDecided,
                false,
            );
        }
        if row.attempts != seen || row.attempts >= crate::workflow::code::ATTEMPT_LIMIT {
            let outcome = if row.attempts >= crate::workflow::code::ATTEMPT_LIMIT {
                ApprovalWrite::CodeLocked
            } else {
                ApprovalWrite::WrongCode
            };
            return close_approval(tx, stamp, run_id, step_id, outcome, false);
        }
        let updated = tx.execute(
            "UPDATE workflow_approval_decisions SET attempts = attempts + 1
             WHERE run_id = ?1 AND step_id = ?2 AND decision IS NULL AND attempts = ?3",
            params![run_id, step_id, seen],
        )?;
        if updated == 0 {
            return close_approval(
                tx,
                stamp,
                run_id,
                step_id,
                ApprovalWrite::AlreadyDecided,
                false,
            );
        }
        let outcome = if seen + 1 >= crate::workflow::code::ATTEMPT_LIMIT {
            ApprovalWrite::CodeLocked
        } else {
            ApprovalWrite::WrongCode
        };
        close_approval(tx, stamp, run_id, step_id, outcome, true)
    }

    /// The outcome already stored for a phone decision id, when this is a retry.
    fn phone_outcome(&self, stamp: Option<&PhoneStamp>) -> StoreResult<Option<ApprovalWrite>> {
        let Some(stamp) = stamp else {
            return Ok(None);
        };
        let Some((outcome, fingerprint)) = remote_prior(&self.conn(), stamp)? else {
            return Ok(None);
        };
        Ok(Some(if fingerprint == stamp.fingerprint {
            approval_from_stored(&outcome)
        } else {
            ApprovalWrite::Conflict
        }))
    }

    /// Remember a refusal that happened before the decision transaction. A retry of the same
    /// id returns it. A window decision does not come through here with a stamp.
    fn note_phone(
        &self,
        stamp: Option<&PhoneStamp>,
        run_id: &str,
        step_id: &str,
        outcome: ApprovalWrite,
    ) -> StoreResult<ApprovalWrite> {
        let Some(stamp) = stamp else {
            return Ok(outcome);
        };
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        close_approval(tx, Some(stamp), run_id, step_id, outcome, false)
    }

    /// Issue the one-time code for an approval that has not been decided. The plain code is
    /// returned once. The row keeps only the salt and the hash, and the attempt count goes
    /// back to zero. A step that already has a decision is left alone and this returns nothing.
    /// Show a new code uses this. A restart reissue uses [`Self::save_approval_code`] and
    /// keeps the attempt count.
    pub fn begin_approval_code(&self, run_id: &str, step_id: &str) -> StoreResult<Option<String>> {
        let (code, salt, hash) = crate::workflow::code::issue();
        self.save_approval_code(run_id, step_id, &code, &salt, &hash, true)
    }

    /// Store a code that was already hashed. `reset_attempts` is Show a new code. A restart
    /// reissue passes false, so five wrong codes stay locked until that button.
    pub(crate) fn save_approval_code(
        &self,
        run_id: &str,
        step_id: &str,
        code: &str,
        salt: &[u8],
        hash: &[u8],
        reset_attempts: bool,
    ) -> StoreResult<Option<String>> {
        let rounds = i64::from(crate::workflow::code::ROUNDS);
        let changed = self.conn().execute(
            "INSERT INTO workflow_approval_decisions
             (run_id, step_id, code_salt, code_hash, code_rounds, attempts)
             VALUES (?1, ?2, ?3, ?4, ?5, 0)
             ON CONFLICT (run_id, step_id) DO UPDATE SET
               code_salt = excluded.code_salt,
               code_hash = excluded.code_hash,
               code_rounds = excluded.code_rounds,
               attempts = CASE WHEN ?6 THEN 0 ELSE workflow_approval_decisions.attempts END
             WHERE workflow_approval_decisions.decision IS NULL",
            params![
                run_id,
                step_id,
                salt,
                hash,
                rounds,
                i64::from(reset_attempts)
            ],
        )?;
        Ok(if changed == 0 {
            None
        } else {
            Some(code.to_owned())
        })
    }

    /// Wrong codes from a terminal have reached the limit, and nobody has decided yet.
    pub fn approval_code_locked(&self, run_id: &str, step_id: &str) -> StoreResult<bool> {
        let attempts: Option<i64> = self
            .conn()
            .query_row(
                "SELECT attempts FROM workflow_approval_decisions
                 WHERE run_id = ?1 AND step_id = ?2 AND decision IS NULL",
                params![run_id, step_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(attempts.is_some_and(|n| n >= crate::workflow::code::ATTEMPT_LIMIT))
    }

    /// The approval is still waiting for a person.
    pub fn approval_is_open(&self, run_id: &str, step_id: &str) -> StoreResult<bool> {
        let row: Option<Option<String>> = self
            .conn()
            .query_row(
                "SELECT decision FROM workflow_approval_decisions
                 WHERE run_id = ?1 AND step_id = ?2",
                params![run_id, step_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(row.is_some_and(|decision| decision.is_none()))
    }

    /// The question is still waiting for a person.
    pub fn question_is_open(&self, run_id: &str, step_id: &str) -> StoreResult<bool> {
        let found: Option<i64> = self
            .conn()
            .query_row(
                "SELECT 1 FROM workflow_waits
                 WHERE run_id = ?1 AND step_id = ?2 AND kind = 'question'
                   AND answer IS NULL AND applied_at IS NULL",
                params![run_id, step_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// Whether `code` matches the hash on the open approval or question. A miss does not
    /// count as a wrong try. The hash and the salt are not returned.
    pub fn presented_code_matches(
        &self,
        run_id: &str,
        step_id: &str,
        code: &str,
    ) -> StoreResult<bool> {
        let conn = self.conn();
        for row in [
            approval_challenge(&conn, run_id, step_id)?,
            answer_challenge(&conn, run_id, step_id)?,
        ]
        .into_iter()
        .flatten()
        {
            if row.decision.is_some() {
                continue;
            }
            let Some(rounds) = u32::try_from(row.rounds)
                .ok()
                .filter(|&count| crate::workflow::code::known_rounds(count))
            else {
                continue;
            };
            if crate::workflow::code::matches(code, &row.salt, &row.hash, rounds) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The waiting step's attempt and the open clarification round. Round 0 is not a question.
    /// None when the step is not on the run.
    pub fn workflow_generation(
        &self,
        run_id: &str,
        step_id: &str,
    ) -> StoreResult<Option<(u32, u32)>> {
        Ok(generation_of(&self.conn(), run_id, step_id)?)
    }

    pub fn workflow_code_attempts(&self, run_id: &str, step_id: &str) -> StoreResult<(u32, bool)> {
        let approval: Option<i64> = self
            .conn()
            .query_row(
                "SELECT attempts FROM workflow_approval_decisions
                 WHERE run_id = ?1 AND step_id = ?2 AND decision IS NULL",
                params![run_id, step_id],
                |row| row.get(0),
            )
            .optional()?;
        let attempts = if let Some(count) = approval {
            count
        } else {
            self.conn()
                .query_row(
                    "SELECT attempts FROM workflow_waits
                     WHERE run_id = ?1 AND step_id = ?2 AND kind = 'question' AND answer IS NULL",
                    params![run_id, step_id],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0)
        };
        let locked = attempts >= crate::workflow::code::ATTEMPT_LIMIT;
        let attempts = u32::try_from(attempts).unwrap_or(u32::MAX);
        Ok((attempts, locked))
    }

    /// A queued run, or a running run whose person has already decided or answered and the
    /// engine has not applied it. Not a way to skip a gate that is still waiting for them.
    /// `None` when the run does not exist.
    pub fn workflow_resume_eligible(&self, run_id: &str) -> StoreResult<Option<bool>> {
        let status: Option<String> = self
            .conn()
            .query_row(
                "SELECT status FROM workflow_runs WHERE id = ?1",
                [run_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(status) = status else {
            return Ok(None);
        };
        if status == "queued" {
            return Ok(Some(true));
        }
        if status != "running" {
            return Ok(Some(false));
        }
        let found: Option<i64> = self
            .conn()
            .query_row(
                "SELECT 1
                 FROM workflow_step_runs s
                 JOIN workflow_waits w ON w.run_id = s.run_id AND w.step_id = s.step_id
                 LEFT JOIN workflow_approval_decisions d
                   ON d.run_id = s.run_id AND d.step_id = s.step_id
                 WHERE s.run_id = ?1 AND s.status = 'waiting' AND w.applied_at IS NULL
                   AND (
                     (w.kind = 'approval' AND d.decision IS NOT NULL)
                     OR (w.kind = 'question' AND w.answer IS NOT NULL)
                   )
                 LIMIT 1",
                [run_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(Some(found.is_some()))
    }

    /// Store `outcome` for this decision id, or return the one already stored.
    pub(crate) fn take_remote_action(
        &self,
        stamp: &PhoneStamp,
        run_id: &str,
        step_id: &str,
        outcome: &str,
    ) -> StoreResult<RemoteTaken> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if let Some((prior, fingerprint)) = remote_prior(&tx, stamp)? {
            return Ok(if fingerprint == stamp.fingerprint {
                RemoteTaken::Same(prior)
            } else {
                RemoteTaken::Conflict
            });
        }
        remember_action(&tx, stamp, run_id, step_id, outcome)?;
        tx.commit()?;
        Ok(RemoteTaken::Fresh(outcome.to_owned()))
    }

    /// A code row exists, decided or not. The app uses this to tell a restart from a step
    /// that has not been given a code yet.
    pub fn approval_code_row(&self, run_id: &str, step_id: &str) -> StoreResult<bool> {
        let found: Option<i64> = self
            .conn()
            .query_row(
                "SELECT 1 FROM workflow_approval_decisions WHERE run_id = ?1 AND step_id = ?2",
                params![run_id, step_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// Whether a run that has just started waiting for approval should show a notification.
    ///
    /// A person who started the run is told. So is Run now on a schedule. A schedule or a
    /// trigger whose `notify` is `never` is not told. `failure` and `always` are told, the
    /// same way a smoke test waiting for approval is.
    pub fn tell_workflow_approval(&self, run_id: &str) -> StoreResult<bool> {
        let conn = self.conn();
        let schedule: Option<(String, i64)> = conn
            .query_row(
                "SELECT s.notify, r.manual FROM schedule_runs r
                 JOIN schedules s ON s.id = r.schedule_id
                 WHERE r.run_id = ?1
                 LIMIT 1",
                [run_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((notify, manual)) = schedule {
            if manual != 0 {
                return Ok(true);
            }
            return Ok(notify != "never");
        }
        let trigger: Option<String> = conn
            .query_row(
                "SELECT t.notify FROM trigger_fires f
                 JOIN triggers t ON t.id = f.trigger_id
                 WHERE f.run_id = ?1
                 LIMIT 1",
                [run_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(notify) = trigger {
            return Ok(notify != "never");
        }
        Ok(true)
    }

    /// Open a human wait. A row that is already there is left as it is, so a restart does not
    /// clear `notified_at` or `applied_at`. False when the row was already there.
    #[allow(clippy::too_many_arguments)]
    pub fn open_workflow_wait(
        &self,
        run_id: &str,
        step_id: &str,
        kind: &str,
        blocked_on: &str,
        action_needed: &str,
        prompt: Option<&str>,
        artifact_refs: &str,
        phase: &str,
    ) -> StoreResult<bool> {
        let written = self.conn().execute(
            "INSERT OR IGNORE INTO workflow_waits
             (run_id, step_id, kind, blocked_on, action_needed, prompt, artifact_refs, phase,
              created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                run_id,
                step_id,
                kind,
                blocked_on,
                action_needed,
                prompt,
                artifact_refs,
                phase,
                now_ms(),
            ],
        )?;
        Ok(written > 0)
    }

    /// Drop a step's wait. A step that starts again calls this, with its decision.
    pub fn clear_workflow_wait(&self, run_id: &str, step_id: &str) -> StoreResult<()> {
        self.conn().execute(
            "DELETE FROM workflow_waits WHERE run_id = ?1 AND step_id = ?2",
            params![run_id, step_id],
        )?;
        Ok(())
    }

    /// Note that the waiting notification was sent. Once: a second call changes nothing.
    pub fn mark_workflow_wait_notified(&self, run_id: &str, step_id: &str) -> StoreResult<bool> {
        Ok(self.conn().execute(
            "UPDATE workflow_waits SET notified_at = ?3
             WHERE run_id = ?1 AND step_id = ?2 AND notified_at IS NULL",
            params![run_id, step_id, now_ms()],
        )? > 0)
    }

    /// The wait on one step, if one was opened.
    pub fn workflow_wait(
        &self,
        run_id: &str,
        step_id: &str,
    ) -> StoreResult<Option<WorkflowWaitRow>> {
        let rows = self.workflow_wait_rows(
            "WHERE w.run_id = ?1 AND w.step_id = ?2",
            params![run_id, step_id],
        )?;
        Ok(rows.into_iter().next())
    }

    /// Waits the engine has not applied, on runs that are still running. Newest first.
    pub fn workflow_waits_unapplied(&self) -> StoreResult<Vec<WorkflowWaitRow>> {
        self.workflow_wait_rows(
            "WHERE w.applied_at IS NULL AND r.status = 'running'
             ORDER BY w.created_at, w.step_id",
            params![],
        )
    }

    fn workflow_wait_rows(
        &self,
        tail: &str,
        values: impl rusqlite::Params,
    ) -> StoreResult<Vec<WorkflowWaitRow>> {
        let sql = format!(
            "SELECT w.run_id, w.step_id, w.kind, w.blocked_on, w.action_needed, w.prompt,
                    w.artifact_refs, w.phase, w.answer, w.actor, w.answered_at, w.applied_at,
                    w.notified_at, w.created_at, r.workflow_id, r.workflow_name, r.workspace_name,
                    r.status
             FROM workflow_waits w
             JOIN workflow_runs r ON r.id = w.run_id
             {tail}"
        );
        let conn = self.conn();
        let mut statement = conn.prepare(&sql)?;
        let rows = statement
            .query_map(values, workflow_wait_from)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Store a clarification's answer. The row must be an unanswered question on a run that
    /// is still running, and the step must still be waiting. A failed or timed-out step is
    /// refused even when the run has not ended. `code` is what a terminal presented. The
    /// window passes none. The code is checked before this write, and the write accepts the
    /// answer only when that hash and attempt count are still on the row. Does not move the
    /// step.
    pub fn answer_workflow_wait(
        &self,
        run_id: &str,
        step_id: &str,
        text: &str,
        actor: &str,
        code: Option<&str>,
    ) -> StoreResult<crate::workflow::waits::AnswerWrite> {
        self.answer_wait(run_id, step_id, text, actor, code, None)
    }

    /// The same write as [`Self::answer_workflow_wait`], from a signed-in phone.
    pub(crate) fn answer_phone_wait(
        &self,
        run_id: &str,
        step_id: &str,
        text: &str,
        actor: &str,
        code: &str,
        stamp: &PhoneStamp,
    ) -> StoreResult<crate::workflow::waits::AnswerWrite> {
        self.answer_wait(run_id, step_id, text, actor, Some(code), Some(stamp))
    }

    fn answer_wait(
        &self,
        run_id: &str,
        step_id: &str,
        text: &str,
        actor: &str,
        code: Option<&str>,
        stamp: Option<&PhoneStamp>,
    ) -> StoreResult<crate::workflow::waits::AnswerWrite> {
        use crate::workflow::waits::AnswerWrite;
        if let Some(prior) = self.phone_answer(stamp)? {
            return Ok(prior);
        }
        let (body, _) = crate::workflow::artifact::cap(text);
        let answer = body.trim().to_owned();
        if answer.is_empty() {
            return self.note_answer(stamp, run_id, step_id, AnswerWrite::Missing);
        }
        let actor = crate::workflow::artifact::actor_name(actor);
        if let Some(stamp) = stamp {
            let matches = {
                let conn = self.conn();
                generation_matches(&conn, stamp, run_id, step_id)?
            };
            if !matches {
                return self.note_answer(Some(stamp), run_id, step_id, AnswerWrite::Stale);
            }
        }
        // A dead step is refused before a guess is spent, so a timeout does not lock the code.
        if let Some(refusal) = self.answer_blocked(run_id, step_id)? {
            return self.note_answer(stamp, run_id, step_id, refusal);
        }
        let expected = if let Some(code) = code {
            match self.check_answer_code(run_id, step_id, code, stamp)? {
                Ok(checked) => Some(checked),
                Err(refusal) => return self.note_answer(stamp, run_id, step_id, refusal),
            }
        } else {
            None
        };
        // A restart can replace the code while the slow check above is hashing.
        // The write below matches the hash that check saw, so the new code is not accepted.
        #[cfg(test)]
        run_code_check_hook();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if let Some(stamp) = stamp {
            if let Some((prior, fingerprint)) = remote_prior(&tx, stamp)? {
                return Ok(if fingerprint == stamp.fingerprint {
                    answer_from_stored(&prior)
                } else {
                    AnswerWrite::Conflict
                });
            }
            if !generation_matches(&tx, stamp, run_id, step_id)? {
                return close_answer(tx, Some(stamp), run_id, step_id, AnswerWrite::Stale, false);
            }
        }
        let now = now_ms();
        let device_id = stamp.map(|item| item.device_id.as_str());
        let remote_key = stamp.map(|item| item.key.as_str());
        let written = if let Some(expected) = expected.as_ref() {
            tx.execute(
                "UPDATE workflow_waits
                 SET answer = ?3, actor = ?4, answered_at = ?5, device_id = ?8, remote_key = ?9
                 WHERE run_id = ?1 AND step_id = ?2 AND kind = 'question'
                   AND answer IS NULL AND applied_at IS NULL
                   AND attempts = ?6 AND code_hash = ?7
                   AND EXISTS (SELECT 1 FROM workflow_runs WHERE id = ?1 AND status = 'running')
                   AND EXISTS (
                     SELECT 1 FROM workflow_step_runs
                     WHERE run_id = ?1 AND step_id = ?2 AND status = 'waiting'
                   )",
                params![
                    run_id,
                    step_id,
                    answer,
                    actor,
                    now,
                    expected.attempts,
                    expected.hash,
                    device_id,
                    remote_key,
                ],
            )?
        } else {
            tx.execute(
                "UPDATE workflow_waits SET answer = ?3, actor = ?4, answered_at = ?5
                 WHERE run_id = ?1 AND step_id = ?2 AND kind = 'question'
                   AND answer IS NULL AND applied_at IS NULL
                   AND EXISTS (SELECT 1 FROM workflow_runs WHERE id = ?1 AND status = 'running')
                   AND EXISTS (
                     SELECT 1 FROM workflow_step_runs
                     WHERE run_id = ?1 AND step_id = ?2 AND status = 'waiting'
                   )",
                params![run_id, step_id, answer, actor, now],
            )?
        };
        if written > 0 {
            // The open round, when this wait was opened by `ys workflow ask`. A wait
            // stored on its own, with no round, is still answered.
            tx.execute(
                "UPDATE workflow_clarification_rounds
                 SET answer = ?3, actor = ?4, answered_at = ?5, device_id = ?6
                 WHERE run_id = ?1 AND step_id = ?2 AND answer IS NULL AND applied_at IS NULL
                   AND round = (
                     SELECT MAX(round) FROM workflow_clarification_rounds
                     WHERE run_id = ?1 AND step_id = ?2 AND answer IS NULL AND applied_at IS NULL
                   )",
                params![run_id, step_id, answer, actor, now, device_id],
            )?;
            return close_answer(tx, stamp, run_id, step_id, AnswerWrite::Recorded, true);
        }
        // Same connection: a second `conn()` would wait on the guard this transaction holds.
        let outcome = answer_refused(&tx, run_id, step_id, expected.is_some())?
            .unwrap_or(AnswerWrite::AlreadyAnswered);
        close_answer(tx, stamp, run_id, step_id, outcome, false)
    }

    fn phone_answer(
        &self,
        stamp: Option<&PhoneStamp>,
    ) -> StoreResult<Option<crate::workflow::waits::AnswerWrite>> {
        let Some(stamp) = stamp else {
            return Ok(None);
        };
        let Some((outcome, fingerprint)) = remote_prior(&self.conn(), stamp)? else {
            return Ok(None);
        };
        Ok(Some(if fingerprint == stamp.fingerprint {
            answer_from_stored(&outcome)
        } else {
            crate::workflow::waits::AnswerWrite::Conflict
        }))
    }

    fn note_answer(
        &self,
        stamp: Option<&PhoneStamp>,
        run_id: &str,
        step_id: &str,
        outcome: crate::workflow::waits::AnswerWrite,
    ) -> StoreResult<crate::workflow::waits::AnswerWrite> {
        let Some(stamp) = stamp else {
            return Ok(outcome);
        };
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        close_answer(tx, Some(stamp), run_id, step_id, outcome, false)
    }

    /// Why this question cannot be answered, before a code is checked. `None` when it can.
    fn answer_blocked(
        &self,
        run_id: &str,
        step_id: &str,
    ) -> StoreResult<Option<crate::workflow::waits::AnswerWrite>> {
        answer_refused(&self.conn(), run_id, step_id, false)
    }

    /// Check a presented answer code before the reply is written.
    fn check_answer_code(
        &self,
        run_id: &str,
        step_id: &str,
        code: &str,
        stamp: Option<&PhoneStamp>,
    ) -> StoreResult<Result<CheckedCode, crate::workflow::waits::AnswerWrite>> {
        use crate::workflow::waits::AnswerWrite;
        let Some(row) = answer_challenge(&self.conn(), run_id, step_id)? else {
            return Ok(Err(AnswerWrite::NoCode));
        };
        if row.attempts >= crate::workflow::code::ATTEMPT_LIMIT {
            return Ok(Err(AnswerWrite::CodeLocked));
        }
        let Some(rounds) = u32::try_from(row.rounds)
            .ok()
            .filter(|&count| crate::workflow::code::known_rounds(count))
        else {
            return Ok(Err(AnswerWrite::CodeUnusable));
        };
        if !crate::workflow::code::matches(code, &row.salt, &row.hash, rounds) {
            return Ok(Err(self.note_wrong_answer(
                run_id,
                step_id,
                row.attempts,
                stamp,
            )?));
        }
        Ok(Ok(CheckedCode {
            attempts: row.attempts,
            hash: row.hash,
        }))
    }

    /// Count one wrong answer code, unless the row changed since it was read.
    fn note_wrong_answer(
        &self,
        run_id: &str,
        step_id: &str,
        seen: i64,
        stamp: Option<&PhoneStamp>,
    ) -> StoreResult<crate::workflow::waits::AnswerWrite> {
        use crate::workflow::waits::AnswerWrite;
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if let Some(stamp) = stamp {
            if let Some((prior, fingerprint)) = remote_prior(&tx, stamp)? {
                return Ok(if fingerprint == stamp.fingerprint {
                    answer_from_stored(&prior)
                } else {
                    AnswerWrite::Conflict
                });
            }
            if !generation_matches(&tx, stamp, run_id, step_id)? {
                return close_answer(tx, Some(stamp), run_id, step_id, AnswerWrite::Stale, false);
            }
        }
        let Some(row) = answer_challenge(&tx, run_id, step_id)? else {
            return close_answer(tx, stamp, run_id, step_id, AnswerWrite::NoCode, false);
        };
        if row.attempts != seen || row.attempts >= crate::workflow::code::ATTEMPT_LIMIT {
            let outcome = if row.attempts >= crate::workflow::code::ATTEMPT_LIMIT {
                AnswerWrite::CodeLocked
            } else {
                AnswerWrite::WrongCode
            };
            return close_answer(tx, stamp, run_id, step_id, outcome, false);
        }
        let updated = tx.execute(
            "UPDATE workflow_waits SET attempts = attempts + 1
             WHERE run_id = ?1 AND step_id = ?2 AND kind = 'question'
               AND answer IS NULL AND attempts = ?3",
            params![run_id, step_id, seen],
        )?;
        if updated == 0 {
            return close_answer(
                tx,
                stamp,
                run_id,
                step_id,
                AnswerWrite::AlreadyAnswered,
                false,
            );
        }
        let outcome = if seen + 1 >= crate::workflow::code::ATTEMPT_LIMIT {
            AnswerWrite::CodeLocked
        } else {
            AnswerWrite::WrongCode
        };
        close_answer(tx, stamp, run_id, step_id, outcome, true)
    }

    /// Issue a new answer code and reset the wrong-try count. The plain code is returned once.
    pub fn begin_answer_code(&self, run_id: &str, step_id: &str) -> StoreResult<Option<String>> {
        let (code, salt, hash) = crate::workflow::code::issue();
        self.save_answer_code(run_id, step_id, &code, &salt, &hash, true)
    }

    /// Store a code that was already hashed on a question that has not been answered.
    /// `reset_attempts` is Show a new code. A restart reissue passes false.
    pub(crate) fn save_answer_code(
        &self,
        run_id: &str,
        step_id: &str,
        code: &str,
        salt: &[u8],
        hash: &[u8],
        reset_attempts: bool,
    ) -> StoreResult<Option<String>> {
        let rounds = i64::from(crate::workflow::code::ROUNDS);
        let changed = self.conn().execute(
            "UPDATE workflow_waits
             SET code_salt = ?3, code_hash = ?4, code_rounds = ?5,
                 attempts = CASE WHEN ?6 THEN 0 ELSE attempts END
             WHERE run_id = ?1 AND step_id = ?2 AND kind = 'question'
               AND answer IS NULL AND applied_at IS NULL",
            params![
                run_id,
                step_id,
                salt,
                hash,
                rounds,
                i64::from(reset_attempts)
            ],
        )?;
        Ok(if changed == 0 {
            None
        } else {
            Some(code.to_owned())
        })
    }

    /// A question wait still holds a code hash. False when the round was reopened and the
    /// hash was cleared, so the driver issues a new code.
    pub fn answer_code_present(&self, run_id: &str, step_id: &str) -> StoreResult<bool> {
        // `optional` wraps the row, so the column itself is read as an integer. A NULL blob
        // cannot be read as `Vec<u8>` even through `Option`.
        let present: Option<i64> = self
            .conn()
            .query_row(
                "SELECT CASE WHEN code_hash IS NOT NULL AND length(code_hash) > 0 THEN 1 ELSE 0 END
                 FROM workflow_waits
                 WHERE run_id = ?1 AND step_id = ?2 AND kind = 'question' AND answer IS NULL",
                params![run_id, step_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(present == Some(1))
    }

    /// Wrong codes from a terminal have reached the limit, and the question is still open.
    pub fn answer_code_locked(&self, run_id: &str, step_id: &str) -> StoreResult<bool> {
        let attempts: Option<i64> = self
            .conn()
            .query_row(
                "SELECT attempts FROM workflow_waits
                 WHERE run_id = ?1 AND step_id = ?2 AND kind = 'question' AND answer IS NULL",
                params![run_id, step_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(attempts.is_some_and(|n| n >= crate::workflow::code::ATTEMPT_LIMIT))
    }

    /// Store one clarification round. Opens or reopens the question wait when `next` is
    /// still within `limit`. Past the limit the round is kept, so the engine can fail the
    /// step, and the person is not asked again.
    #[allow(clippy::too_many_arguments)]
    pub fn record_clarification(
        &self,
        run_id: &str,
        step_id: &str,
        questions: &str,
        prompt: &str,
        limit: u32,
        artifact_refs: &str,
        phase: &str,
    ) -> StoreResult<crate::workflow::clarify::AskWrite> {
        use crate::workflow::clarify::AskWrite;
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let running: Option<String> = tx
            .query_row(
                "SELECT status FROM workflow_runs WHERE id = ?1",
                params![run_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(status) = running else {
            return Ok(AskWrite::MissingRun);
        };
        if status != "running" {
            return Ok(AskWrite::RunEnded { status });
        }
        let step_status: Option<String> = tx
            .query_row(
                "SELECT status FROM workflow_step_runs WHERE run_id = ?1 AND step_id = ?2",
                params![run_id, step_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(step_status) = step_status else {
            return Ok(AskWrite::MissingStep);
        };
        if !matches!(step_status.as_str(), "pending" | "running" | "waiting") {
            return Ok(AskWrite::NotWaiting {
                status: step_status,
            });
        }
        let (count, unanswered, unsent): (i64, i64, i64) = tx.query_row(
            "SELECT COUNT(*),
                    COALESCE(SUM(CASE WHEN applied_at IS NULL AND answer IS NULL THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN answer IS NOT NULL AND typed_at IS NULL THEN 1 ELSE 0 END), 0)
             FROM workflow_clarification_rounds
             WHERE run_id = ?1 AND step_id = ?2",
            params![run_id, step_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        if unanswered > 0 {
            return Ok(AskWrite::AlreadyWaiting);
        }
        // An answer not yet typed, including one claimed and not confirmed, blocks the next ask.
        if unsent > 0 {
            return Ok(AskWrite::NotSentBack);
        }
        let next = u32::try_from(count).unwrap_or(u32::MAX).saturating_add(1);
        let now = now_ms();
        tx.execute(
            "INSERT INTO workflow_clarification_rounds
             (run_id, step_id, round, questions, asked_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![run_id, step_id, i64::from(next), questions, now],
        )?;
        if next > limit {
            tx.commit()?;
            return Ok(AskWrite::TooMany { asked: next, limit });
        }
        tx.execute(
            "INSERT INTO workflow_waits
             (run_id, step_id, kind, blocked_on, action_needed, prompt, artifact_refs, phase,
              created_at)
             VALUES (?1, ?2, 'question', ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(run_id, step_id) DO UPDATE SET
               kind = 'question',
               blocked_on = excluded.blocked_on,
               action_needed = excluded.action_needed,
               prompt = excluded.prompt,
               artifact_refs = excluded.artifact_refs,
               phase = excluded.phase,
               answer = NULL,
               actor = NULL,
               answered_at = NULL,
               applied_at = NULL,
               notified_at = NULL,
               code_salt = NULL,
               code_hash = NULL,
               attempts = 0",
            params![
                run_id,
                step_id,
                crate::workflow::waits::BLOCKED_QUESTION,
                crate::workflow::waits::ACTION_QUESTION,
                prompt,
                artifact_refs,
                phase,
                now,
            ],
        )?;
        tx.commit()?;
        Ok(AskWrite::Recorded { round: next })
    }

    /// Replace the agent's written outcome for one step.
    pub fn record_clarification_summary(
        &self,
        run_id: &str,
        step_id: &str,
        summary: &str,
    ) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO workflow_clarification_summaries
             (run_id, step_id, summary, recorded_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(run_id, step_id) DO UPDATE SET
               summary = excluded.summary,
               recorded_at = excluded.recorded_at",
            params![run_id, step_id, summary, now_ms()],
        )?;
        Ok(())
    }

    /// Every round for one step, oldest first.
    pub fn clarification_rounds(
        &self,
        run_id: &str,
        step_id: &str,
    ) -> StoreResult<Vec<crate::workflow::clarify::Round>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT round, questions, answer, actor, asked_at, answered_at, applied_at, typed_at
             FROM workflow_clarification_rounds
             WHERE run_id = ?1 AND step_id = ?2
             ORDER BY round",
        )?;
        let rows = statement
            .query_map(params![run_id, step_id], |row| {
                let round: i64 = row.get(0)?;
                Ok(crate::workflow::clarify::Round {
                    round: u32::try_from(round).unwrap_or(0),
                    questions: row.get(1)?,
                    answer: row.get(2)?,
                    actor: row.get(3)?,
                    asked_at: row.get(4)?,
                    answered_at: row.get(5)?,
                    applied_at: row.get(6)?,
                    typed_at: row.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The summary recorded for one step, if the agent wrote one.
    pub fn clarification_summary(
        &self,
        run_id: &str,
        step_id: &str,
    ) -> StoreResult<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT summary FROM workflow_clarification_summaries
                 WHERE run_id = ?1 AND step_id = ?2",
                params![run_id, step_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Claim one answered round, and its wait, before typing it into the session. False
    /// when that round was already claimed, the run is not running, or the step is not
    /// waiting, so a cancel or a halt does not type into a dead run. The answer text is
    /// left where it was. `typed_at` stays null until the keystrokes are confirmed.
    pub fn claim_clarification_answer(
        &self,
        run_id: &str,
        step_id: &str,
        round: u32,
        note: &str,
    ) -> StoreResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let now = now_ms();
        let claimed = tx.execute(
            "UPDATE workflow_clarification_rounds SET applied_at = ?4
             WHERE run_id = ?1 AND step_id = ?2 AND round = ?3
               AND answer IS NOT NULL AND applied_at IS NULL AND typed_at IS NULL
               AND EXISTS (SELECT 1 FROM workflow_runs WHERE id = ?1 AND status = 'running')
               AND EXISTS (
                 SELECT 1 FROM workflow_step_runs
                 WHERE run_id = ?1 AND step_id = ?2 AND status = 'waiting'
               )",
            params![run_id, step_id, i64::from(round), now],
        )?;
        if claimed == 0 {
            return Ok(false);
        }
        let waited = tx.execute(
            "UPDATE workflow_waits SET applied_at = ?3
             WHERE run_id = ?1 AND step_id = ?2 AND kind = 'question' AND applied_at IS NULL
               AND EXISTS (SELECT 1 FROM workflow_runs WHERE id = ?1 AND status = 'running')
               AND EXISTS (
                 SELECT 1 FROM workflow_step_runs
                 WHERE run_id = ?1 AND step_id = ?2 AND status = 'waiting'
               )",
            params![run_id, step_id, now],
        )?;
        if waited == 0 {
            return Ok(false);
        }
        tx.execute(
            "UPDATE workflow_step_runs SET note = ?3
             WHERE run_id = ?1 AND step_id = ?2",
            params![run_id, step_id, note],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Drop a claim that did not type anything, so the next tick can take it again.
    /// A round that already has `typed_at` is left claimed.
    pub fn release_clarification_claim(
        &self,
        run_id: &str,
        step_id: &str,
        round: u32,
    ) -> StoreResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let released = tx.execute(
            "UPDATE workflow_clarification_rounds SET applied_at = NULL
             WHERE run_id = ?1 AND step_id = ?2 AND round = ?3
               AND applied_at IS NOT NULL AND typed_at IS NULL",
            params![run_id, step_id, i64::from(round)],
        )?;
        if released == 0 {
            return Ok(false);
        }
        tx.execute(
            "UPDATE workflow_waits SET applied_at = NULL
             WHERE run_id = ?1 AND step_id = ?2 AND kind = 'question' AND applied_at IS NOT NULL",
            params![run_id, step_id],
        )?;
        tx.execute(
            "UPDATE workflow_step_runs SET note = NULL
             WHERE run_id = ?1 AND step_id = ?2 AND status = 'waiting'",
            params![run_id, step_id],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// The keystrokes for this round came back as done. Set only after typing, never as
    /// part of the claim.
    pub fn mark_clarification_typed(
        &self,
        run_id: &str,
        step_id: &str,
        round: u32,
    ) -> StoreResult<bool> {
        Ok(self.conn().execute(
            "UPDATE workflow_clarification_rounds SET typed_at = ?4
             WHERE run_id = ?1 AND step_id = ?2 AND round = ?3
               AND applied_at IS NOT NULL AND typed_at IS NULL",
            params![run_id, step_id, i64::from(round), now_ms()],
        )? > 0)
    }

    /// Replace these artifacts in one change. A second call with the same names updates the
    /// bodies, so a repair after a crash does not leave two copies.
    pub fn upsert_workflow_artifacts(
        &self,
        run_id: &str,
        step_id: &str,
        artifacts: &[NewWorkflowArtifact],
    ) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let now = now_ms();
        let attempt = attempt_of(&tx, run_id, step_id)?;
        for artifact in artifacts {
            archive_named_artifact(&tx, run_id, &artifact.name)?;
            tx.execute(
                "INSERT INTO workflow_artifacts
                 (run_id, name, step_id, source, detail, body, truncated, updated_at, attempt)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(run_id, name) DO UPDATE SET
                   step_id = excluded.step_id,
                   source = excluded.source,
                   detail = excluded.detail,
                   body = excluded.body,
                   truncated = excluded.truncated,
                   updated_at = excluded.updated_at,
                   attempt = excluded.attempt",
                params![
                    run_id,
                    artifact.name,
                    step_id,
                    artifact.source,
                    artifact.detail,
                    artifact.body,
                    i64::from(artifact.truncated),
                    now,
                    attempt,
                ],
            )?;
            keep_artifact_version(
                &tx,
                run_id,
                &artifact.name,
                attempt,
                step_id,
                &artifact.source,
                artifact.detail.as_deref(),
                &artifact.body,
                artifact.truncated,
                now,
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Store `artifacts` and move the step, or change neither. The move is taken only while the
    /// run is still running and the step is in one of `from`. False, and the artifacts are not
    /// written, when that move does not apply: the run stopped, or the step moved first.
    #[allow(clippy::too_many_arguments)]
    pub fn finish_step_with_artifacts(
        &self,
        run_id: &str,
        step_id: &str,
        from: &[StepStatus],
        to: StepStatus,
        artifacts: &[NewWorkflowArtifact],
        outputs: Option<&str>,
        note: Option<&str>,
        outcome: Option<&str>,
        clear_outcome: bool,
    ) -> StoreResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let now = now_ms();
        let attempt = attempt_of(&tx, run_id, step_id)?;
        archive_step_artifacts(&tx, run_id, step_id)?;
        tx.execute(
            "DELETE FROM workflow_artifacts WHERE run_id = ? AND step_id = ?",
            params![run_id, step_id],
        )?;
        for artifact in artifacts {
            tx.execute(
                "INSERT INTO workflow_artifacts
                 (run_id, name, step_id, source, detail, body, truncated, updated_at, attempt)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    run_id,
                    artifact.name,
                    step_id,
                    artifact.source,
                    artifact.detail,
                    artifact.body,
                    i64::from(artifact.truncated),
                    now,
                    attempt,
                ],
            )?;
            keep_artifact_version(
                &tx,
                run_id,
                &artifact.name,
                attempt,
                step_id,
                &artifact.source,
                artifact.detail.as_deref(),
                &artifact.body,
                artifact.truncated,
                now,
            )?;
        }
        let marks = from.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "UPDATE workflow_step_runs
             SET status = ?1,
                 attempts = attempts + CASE
                     WHEN status = 'pending' AND ?1 IN ('running', 'waiting', 'succeeded') THEN 1
                     ELSE 0
                 END,
                 started_at = CASE WHEN ?2 THEN started_at ELSE COALESCE(started_at, ?3) END,
                 ended_at = CASE WHEN ?2 THEN ?3 ELSE ended_at END,
                 outputs = COALESCE(?4, outputs),
                 note = COALESCE(?5, note),
                 outcome = CASE WHEN ?6 THEN NULL ELSE COALESCE(?7, outcome) END
             WHERE run_id = ?8 AND step_id = ?9 AND status IN ({marks})
               AND EXISTS (SELECT 1 FROM workflow_runs WHERE id = ?8 AND status = 'running')"
        );
        let mut values: Vec<rusqlite::types::Value> = vec![
            to.as_str().to_owned().into(),
            i64::from(to.is_final()).into(),
            now.into(),
            outputs.map(str::to_owned).into(),
            note.map(str::to_owned).into(),
            i64::from(clear_outcome).into(),
            outcome.map(str::to_owned).into(),
            run_id.to_owned().into(),
            step_id.to_owned().into(),
        ];
        values.extend(from.iter().map(|status| status.as_str().to_owned().into()));
        let moved = tx.execute(&sql, rusqlite::params_from_iter(values))? > 0;
        if !moved {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    /// A queued run starts, with `context` replacing what it knew, when given. False when it was
    /// not queued any more — cancelled in between.
    pub fn start_workflow_run(&self, id: &str, context: Option<&str>) -> StoreResult<bool> {
        Ok(self.conn().execute(
            "UPDATE workflow_runs SET status = 'running', started_at = ?,
                                      context = COALESCE(?, context)
             WHERE id = ? AND status = 'queued'",
            params![now_ms(), context, id],
        )? > 0)
    }

    /// Replace a running run's context. A pull request found after the run was queued is written
    /// here, so a restart still knows it. False when the run is no longer running.
    pub fn set_workflow_run_context(&self, id: &str, context: &str) -> StoreResult<bool> {
        Ok(self.conn().execute(
            "UPDATE workflow_runs SET context = ?1 WHERE id = ?2 AND status = 'running'",
            params![context, id],
        )? > 0)
    }

    /// Move a step on, only if its run is still running and the step is in one of `from`. False
    /// otherwise, and nothing changes: the run was cancelled, or someone else moved it first.
    /// `outputs` and `note`, when given, replace those columns. `clear_outcome` sets the
    /// outcome back to nothing, which a step that starts again needs. Otherwise `outcome`,
    /// when given, replaces it, and when absent leaves it.
    #[allow(clippy::too_many_arguments)]
    pub fn move_workflow_step(
        &self,
        run_id: &str,
        step_id: &str,
        from: &[StepStatus],
        to: StepStatus,
        outputs: Option<&str>,
        note: Option<&str>,
        outcome: Option<&str>,
        clear_outcome: bool,
    ) -> StoreResult<bool> {
        let now = now_ms();
        let marks = from.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "UPDATE workflow_step_runs
             SET status = ?1,
                 attempts = attempts + CASE
                     WHEN status = 'pending' AND ?1 IN ('running', 'waiting', 'succeeded') THEN 1
                     ELSE 0
                 END,
                 started_at = CASE WHEN ?2 THEN started_at ELSE COALESCE(started_at, ?3) END,
                 ended_at = CASE WHEN ?2 THEN ?3 ELSE ended_at END,
                 outputs = COALESCE(?4, outputs),
                 note = COALESCE(?5, note),
                 outcome = CASE WHEN ?6 THEN NULL ELSE COALESCE(?7, outcome) END
             WHERE run_id = ?8 AND step_id = ?9 AND status IN ({marks})
               AND EXISTS (SELECT 1 FROM workflow_runs WHERE id = ?8 AND status = 'running')"
        );
        // A step that goes straight from pending to an end, skipped say, never started, and
        // keeps no start time.
        let mut values: Vec<rusqlite::types::Value> = vec![
            to.as_str().to_owned().into(),
            i64::from(to.is_final()).into(),
            now.into(),
            outputs.map(str::to_owned).into(),
            note.map(str::to_owned).into(),
            i64::from(clear_outcome).into(),
            outcome.map(str::to_owned).into(),
            run_id.to_owned().into(),
            step_id.to_owned().into(),
        ];
        values.extend(from.iter().map(|s| s.as_str().to_owned().into()));
        self.move_in_transaction(&sql, values, run_id, step_id, &[])
    }

    /// [`Self::move_workflow_step`], and store `artifacts` in the same change. A forward
    /// failure writes `failure-<step>` here, so a crash cannot succeed the step and drop the note.
    #[allow(clippy::too_many_arguments)]
    pub fn move_workflow_step_leaving(
        &self,
        run_id: &str,
        step_id: &str,
        from: &[StepStatus],
        to: StepStatus,
        outputs: Option<&str>,
        note: Option<&str>,
        outcome: Option<&str>,
        clear_outcome: bool,
        artifacts: &[NewWorkflowArtifact],
    ) -> StoreResult<bool> {
        let now = now_ms();
        let marks = from.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "UPDATE workflow_step_runs
             SET status = ?1,
                 attempts = attempts + CASE
                     WHEN status = 'pending' AND ?1 IN ('running', 'waiting', 'succeeded') THEN 1
                     ELSE 0
                 END,
                 started_at = CASE WHEN ?2 THEN started_at ELSE COALESCE(started_at, ?3) END,
                 ended_at = CASE WHEN ?2 THEN ?3 ELSE ended_at END,
                 outputs = COALESCE(?4, outputs),
                 note = COALESCE(?5, note),
                 outcome = CASE WHEN ?6 THEN NULL ELSE COALESCE(?7, outcome) END
             WHERE run_id = ?8 AND step_id = ?9 AND status IN ({marks})
               AND EXISTS (SELECT 1 FROM workflow_runs WHERE id = ?8 AND status = 'running')"
        );
        let mut values: Vec<rusqlite::types::Value> = vec![
            to.as_str().to_owned().into(),
            i64::from(to.is_final()).into(),
            now.into(),
            outputs.map(str::to_owned).into(),
            note.map(str::to_owned).into(),
            i64::from(clear_outcome).into(),
            outcome.map(str::to_owned).into(),
            run_id.to_owned().into(),
            step_id.to_owned().into(),
        ];
        values.extend(from.iter().map(|s| s.as_str().to_owned().into()));
        self.move_in_transaction(&sql, values, run_id, step_id, artifacts)
    }

    fn move_in_transaction(
        &self,
        sql: &str,
        values: Vec<rusqlite::types::Value>,
        run_id: &str,
        step_id: &str,
        artifacts: &[NewWorkflowArtifact],
    ) -> StoreResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let now = now_ms();
        let moved = tx.execute(sql, rusqlite::params_from_iter(values))? > 0;
        if !moved {
            return Ok(false);
        }
        if !artifacts.is_empty() {
            let attempt = attempt_of(&tx, run_id, step_id)?;
            for artifact in artifacts {
                archive_named_artifact(&tx, run_id, &artifact.name)?;
                tx.execute(
                    "INSERT INTO workflow_artifacts
                     (run_id, name, step_id, source, detail, body, truncated, updated_at, attempt)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                     ON CONFLICT(run_id, name) DO UPDATE SET
                       step_id = excluded.step_id,
                       source = excluded.source,
                       detail = excluded.detail,
                       body = excluded.body,
                       truncated = excluded.truncated,
                       updated_at = excluded.updated_at,
                       attempt = excluded.attempt",
                    params![
                        run_id,
                        artifact.name,
                        step_id,
                        artifact.source,
                        artifact.detail,
                        artifact.body,
                        i64::from(artifact.truncated),
                        now,
                        attempt,
                    ],
                )?;
                keep_artifact_version(
                    &tx,
                    run_id,
                    &artifact.name,
                    attempt,
                    step_id,
                    &artifact.source,
                    artifact.detail.as_deref(),
                    &artifact.body,
                    artifact.truncated,
                    now,
                )?;
            }
        }
        tx.commit()?;
        Ok(true)
    }

    /// The same move as [`Self::move_workflow_step`], except it does not apply once a decision
    /// has been recorded. An approval timeout uses this, so a decision that landed first is
    /// what the next tick applies. A code row with no decision yet does not block the timeout.
    #[allow(clippy::too_many_arguments)]
    pub fn move_workflow_step_unless_decided(
        &self,
        run_id: &str,
        step_id: &str,
        from: &[StepStatus],
        to: StepStatus,
        outputs: Option<&str>,
        note: Option<&str>,
        outcome: Option<&str>,
        clear_outcome: bool,
    ) -> StoreResult<bool> {
        let now = now_ms();
        let marks = from.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "UPDATE workflow_step_runs
             SET status = ?1,
                 attempts = attempts + CASE
                     WHEN status = 'pending' AND ?1 IN ('running', 'waiting', 'succeeded') THEN 1
                     ELSE 0
                 END,
                 started_at = CASE WHEN ?2 THEN started_at ELSE COALESCE(started_at, ?3) END,
                 ended_at = CASE WHEN ?2 THEN ?3 ELSE ended_at END,
                 outputs = COALESCE(?4, outputs),
                 note = COALESCE(?5, note),
                 outcome = CASE WHEN ?6 THEN NULL ELSE COALESCE(?7, outcome) END
             WHERE run_id = ?8 AND step_id = ?9 AND status IN ({marks})
               AND EXISTS (SELECT 1 FROM workflow_runs WHERE id = ?8 AND status = 'running')
               AND NOT EXISTS (
                 SELECT 1 FROM workflow_approval_decisions
                 WHERE run_id = ?8 AND step_id = ?9 AND decision IS NOT NULL
               )"
        );
        let mut values: Vec<rusqlite::types::Value> = vec![
            to.as_str().to_owned().into(),
            i64::from(to.is_final()).into(),
            now.into(),
            outputs.map(str::to_owned).into(),
            note.map(str::to_owned).into(),
            i64::from(clear_outcome).into(),
            outcome.map(str::to_owned).into(),
            run_id.to_owned().into(),
            step_id.to_owned().into(),
        ];
        values.extend(from.iter().map(|s| s.as_str().to_owned().into()));
        Ok(self
            .conn()
            .execute(&sql, rusqlite::params_from_iter(values))?
            > 0)
    }

    /// Move a step, mark its human wait applied, and write the decision's artifacts, or do
    /// none of those. They are one change, so a crash cannot apply the decision twice, forget
    /// that it was applied, or leave the `changes-<step>` artifact missing. A wait row that
    /// is not there yet does not block the move: a run from before waits still moves.
    #[allow(clippy::too_many_arguments)]
    pub fn move_workflow_step_applying_wait(
        &self,
        run_id: &str,
        step_id: &str,
        from: &[StepStatus],
        to: StepStatus,
        outputs: Option<&str>,
        note: Option<&str>,
        outcome: Option<&str>,
        clear_outcome: bool,
        artifacts: &[NewWorkflowArtifact],
    ) -> StoreResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let now = now_ms();
        let marks = from.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "UPDATE workflow_step_runs
             SET status = ?1,
                 attempts = attempts + CASE
                     WHEN status = 'pending' AND ?1 IN ('running', 'waiting', 'succeeded') THEN 1
                     ELSE 0
                 END,
                 started_at = CASE WHEN ?2 THEN started_at ELSE COALESCE(started_at, ?3) END,
                 ended_at = CASE WHEN ?2 THEN ?3 ELSE ended_at END,
                 outputs = COALESCE(?4, outputs),
                 note = COALESCE(?5, note),
                 outcome = CASE WHEN ?6 THEN NULL ELSE COALESCE(?7, outcome) END
             WHERE run_id = ?8 AND step_id = ?9 AND status IN ({marks})
               AND EXISTS (SELECT 1 FROM workflow_runs WHERE id = ?8 AND status = 'running')"
        );
        let mut values: Vec<rusqlite::types::Value> = vec![
            to.as_str().to_owned().into(),
            i64::from(to.is_final()).into(),
            now.into(),
            outputs.map(str::to_owned).into(),
            note.map(str::to_owned).into(),
            i64::from(clear_outcome).into(),
            outcome.map(str::to_owned).into(),
            run_id.to_owned().into(),
            step_id.to_owned().into(),
        ];
        values.extend(from.iter().map(|status| status.as_str().to_owned().into()));
        let moved = tx.execute(&sql, rusqlite::params_from_iter(values))? > 0;
        if !moved {
            return Ok(false);
        }
        tx.execute(
            "UPDATE workflow_waits SET applied_at = ?3
             WHERE run_id = ?1 AND step_id = ?2 AND applied_at IS NULL",
            params![run_id, step_id, now],
        )?;
        let attempt = attempt_of(&tx, run_id, step_id)?;
        for artifact in artifacts {
            archive_named_artifact(&tx, run_id, &artifact.name)?;
            tx.execute(
                "INSERT INTO workflow_artifacts
                 (run_id, name, step_id, source, detail, body, truncated, updated_at, attempt)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(run_id, name) DO UPDATE SET
                   step_id = excluded.step_id,
                   source = excluded.source,
                   detail = excluded.detail,
                   body = excluded.body,
                   truncated = excluded.truncated,
                   updated_at = excluded.updated_at,
                   attempt = excluded.attempt",
                params![
                    run_id,
                    artifact.name,
                    step_id,
                    artifact.source,
                    artifact.detail,
                    artifact.body,
                    i64::from(artifact.truncated),
                    now,
                    attempt,
                ],
            )?;
            keep_artifact_version(
                &tx,
                run_id,
                &artifact.name,
                attempt,
                step_id,
                &artifact.source,
                artifact.detail.as_deref(),
                &artifact.body,
                artifact.truncated,
                now,
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Send a run back to earlier steps, once. False when this step is no longer in `from` at
    /// attempt `seen`: a restart already applied it, or the step moved. Attempt counts stay as
    /// they are. Approval decisions and waits on the steps that run again are removed, so the
    /// next pass needs a new decision. `feedback`, when set, is stored at attempt `seen`.
    /// A smoke test those steps were still running is cancelled in this same change, so a
    /// crash after the commit still leaves it cancelled.
    pub fn rewind_workflow(
        &self,
        run_id: &str,
        step_id: &str,
        from: &[StepStatus],
        seen: u32,
        steps: &[String],
        feedback: &[NewWorkflowArtifact],
    ) -> StoreResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let now = now_ms();
        // Read before the updates below clear the outputs that name the test.
        let tests = test_runs_a_rewind_clears(&tx, run_id, steps)?;
        let marks = from.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "UPDATE workflow_step_runs
             SET status = 'pending',
                 started_at = NULL,
                 ended_at = NULL,
                 outputs = '{{}}',
                 note = NULL,
                 outcome = NULL
             WHERE run_id = ?1 AND step_id = ?2 AND attempts = ?3 AND status IN ({marks})
               AND EXISTS (SELECT 1 FROM workflow_runs WHERE id = ?1 AND status = 'running')"
        );
        let mut values: Vec<rusqlite::types::Value> = vec![
            run_id.to_owned().into(),
            step_id.to_owned().into(),
            i64::from(seen).into(),
        ];
        values.extend(from.iter().map(|status| status.as_str().to_owned().into()));
        if tx.execute(&sql, rusqlite::params_from_iter(values))? == 0 {
            return Ok(false);
        }
        for id in steps {
            tx.execute(
                "UPDATE workflow_step_runs
                 SET status = 'pending',
                     started_at = NULL,
                     ended_at = NULL,
                     outputs = '{}',
                     note = NULL,
                     outcome = NULL
                 WHERE run_id = ?1 AND step_id = ?2",
                params![run_id, id],
            )?;
            retire_step_feedback(&tx, run_id, id)?;
            archive_approval(&tx, run_id, id, now)?;
            tx.execute(
                "DELETE FROM workflow_approval_decisions WHERE run_id = ?1 AND step_id = ?2",
                params![run_id, id],
            )?;
            tx.execute(
                "DELETE FROM workflow_waits WHERE run_id = ?1 AND step_id = ?2",
                params![run_id, id],
            )?;
            archive_clarification(&tx, run_id, id, now)?;
            tx.execute(
                "DELETE FROM workflow_clarification_rounds WHERE run_id = ?1 AND step_id = ?2",
                params![run_id, id],
            )?;
            tx.execute(
                "DELETE FROM workflow_clarification_summaries WHERE run_id = ?1 AND step_id = ?2",
                params![run_id, id],
            )?;
        }
        for artifact in feedback {
            // The note belongs to the step named in changes-<step> or failure-<step>,
            // which may not be the step whose attempt count gated this rewind.
            let owner = crate::workflow::artifact::feedback_step(&artifact.name).unwrap_or(step_id);
            let attempt = attempt_of(&tx, run_id, owner)?;
            archive_named_artifact(&tx, run_id, &artifact.name)?;
            tx.execute(
                "INSERT INTO workflow_artifacts
                 (run_id, name, step_id, source, detail, body, truncated, updated_at, attempt)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(run_id, name) DO UPDATE SET
                   step_id = excluded.step_id,
                   source = excluded.source,
                   detail = excluded.detail,
                   body = excluded.body,
                   truncated = excluded.truncated,
                   updated_at = excluded.updated_at,
                   attempt = excluded.attempt",
                params![
                    run_id,
                    artifact.name,
                    owner,
                    artifact.source,
                    artifact.detail,
                    artifact.body,
                    i64::from(artifact.truncated),
                    now,
                    attempt,
                ],
            )?;
            keep_artifact_version(
                &tx,
                run_id,
                &artifact.name,
                attempt,
                owner,
                &artifact.source,
                artifact.detail.as_deref(),
                &artifact.body,
                artifact.truncated,
                now,
            )?;
        }
        for test_run in &tests {
            smoke::cancel_test_in(
                &tx,
                test_run,
                "The workflow is running this step again.",
                now,
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// A running run ends as `succeeded` or `failed`. False when it was not running any more.
    pub fn finish_workflow_run(
        &self,
        id: &str,
        status: &str,
        error: Option<&str>,
    ) -> StoreResult<bool> {
        Ok(self.conn().execute(
            "UPDATE workflow_runs SET status = ?, error = ?, ended_at = ?
             WHERE id = ? AND status IN ('queued', 'running')",
            params![status, error, now_ms(), id],
        )? > 0)
    }

    /// Cancel a queued or running run: the run and every step not yet finished. Sessions it
    /// started are not touched. False when the run had already ended.
    pub fn cancel_workflow_run(&self, id: &str, reason: &str) -> StoreResult<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let now = now_ms();
        let changed = tx.execute(
            "UPDATE workflow_runs SET status = 'cancelled', error = ?, ended_at = ?
             WHERE id = ? AND status IN ('queued', 'running')",
            params![reason, now, id],
        )? > 0;
        if changed {
            tx.execute(
                "UPDATE workflow_step_runs SET status = 'cancelled', ended_at = ?
                 WHERE run_id = ? AND status IN ('pending', 'running', 'waiting')",
                params![now, id],
            )?;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Take a failed run up again from where it stopped. The run goes back to `running`, and
    /// every step that did not succeed goes back to `pending`: the one that failed, and the
    /// ones skipped or cancelled because of it. Steps that succeeded keep what they left.
    ///
    /// A step that goes back is a new attempt, as after a rewind: its decision, its question
    /// and its `changes-*` and `failure-*` notes are archived and removed, its attempt count
    /// stays, and a smoke test it was still waiting on is cancelled. `context`, when given,
    /// replaces what the run knew. One transaction, so the run is never running with its
    /// failed step still failed, and "one at a time" holds as it does for a new run.
    pub fn continue_workflow_run(&self, id: &str, context: Option<&str>) -> StoreResult<Continued> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let now = now_ms();
        let run: Option<(String, String, Option<String>)> = tx
            .query_row(
                "SELECT status, workflow_id, workspace_id FROM workflow_runs WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((status, workflow_id, workspace_id)) = run else {
            return Ok(Continued::Missing);
        };
        if status != "failed" {
            return Ok(Continued::NotFailed(status));
        }
        let other: Option<String> = tx
            .query_row(
                "SELECT id FROM workflow_runs WHERE workflow_id = ?1 AND workspace_id IS ?2
                   AND status IN ('queued', 'running')",
                params![workflow_id, workspace_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(other) = other {
            return Ok(Continued::AlreadyRunning(other));
        }
        let steps: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT step_id FROM workflow_step_runs
                 WHERE run_id = ?1 AND status IN ('failed', 'skipped', 'cancelled')
                 ORDER BY position",
            )?;
            let rows = stmt.query_map([id], |row| row.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        // Read before the updates below clear the outputs that name the test.
        let tests = test_runs_a_rewind_clears(&tx, id, &steps)?;
        for step in &steps {
            tx.execute(
                "UPDATE workflow_step_runs
                 SET status = 'pending',
                     started_at = NULL,
                     ended_at = NULL,
                     outputs = '{}',
                     note = NULL,
                     outcome = NULL
                 WHERE run_id = ?1 AND step_id = ?2",
                params![id, step],
            )?;
            retire_step_feedback(&tx, id, step)?;
            archive_approval(&tx, id, step, now)?;
            tx.execute(
                "DELETE FROM workflow_approval_decisions WHERE run_id = ?1 AND step_id = ?2",
                params![id, step],
            )?;
            tx.execute(
                "DELETE FROM workflow_waits WHERE run_id = ?1 AND step_id = ?2",
                params![id, step],
            )?;
            archive_clarification(&tx, id, step, now)?;
            tx.execute(
                "DELETE FROM workflow_clarification_rounds WHERE run_id = ?1 AND step_id = ?2",
                params![id, step],
            )?;
            tx.execute(
                "DELETE FROM workflow_clarification_summaries WHERE run_id = ?1 AND step_id = ?2",
                params![id, step],
            )?;
        }
        for test_run in &tests {
            smoke::cancel_test_in(
                &tx,
                test_run,
                "The workflow is running this step again.",
                now,
            )?;
        }
        tx.execute(
            "UPDATE workflow_runs
             SET status = 'running', error = NULL, ended_at = NULL,
                 context = COALESCE(?2, context)
             WHERE id = ?1 AND status = 'failed'",
            params![id, context],
        )?;
        tx.commit()?;
        Ok(Continued::Continued(steps))
    }

    /// This machine as a host, when Remote is on.
    pub fn remote_host(&self) -> StoreResult<Option<RemoteHostRow>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT server_url, server_id, host_id, device_id, name, enabled_at, email
                 FROM remote_host",
                [],
                |r| {
                    Ok(RemoteHostRow {
                        server_url: r.get(0)?,
                        server_id: r.get(1)?,
                        host_id: r.get(2)?,
                        device_id: r.get(3)?,
                        name: r.get(4)?,
                        enabled_at: r.get(5)?,
                        email: r.get(6)?,
                    })
                },
            )
            .optional()?)
    }

    /// Turn Remote on, or move it to another server. Grants from an earlier server are dropped
    /// in the same step: they were that server's devices.
    pub fn set_remote_host(&self, host: &RemoteHostRow) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        write_remote_host(&tx, host)?;
        tx.commit()?;
        Ok(())
    }

    /// The sign-in that only reached others lets them reach this machine too, as `host`: one
    /// step, so there is never both or neither.
    pub fn remote_computer_becomes_host(&self, host: &RemoteHostRow) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM remote_computer_forgotten", [])?;
        tx.execute("DELETE FROM remote_computer", [])?;
        write_remote_host(&tx, host)?;
        tx.commit()?;
        Ok(())
    }

    /// The host stops being one, and stays signed in as `computer` to reach others: every grant
    /// and everything kept for sync go, as when Remote is turned off.
    pub fn remote_host_becomes_computer(&self, computer: &RemoteComputerRow) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM remote_grants", [])?;
        tx.execute("DELETE FROM remote_host", [])?;
        sync::forget_sync(&tx)?;
        write_remote_computer(&tx, computer)?;
        tx.commit()?;
        Ok(())
    }

    /// Whether this host still has to be moved to letting its account's devices in, or its
    /// person told that it was.
    pub fn remote_opened(&self) -> StoreResult<RemoteOpened> {
        let state: Option<i64> = self
            .conn()
            .query_row("SELECT opened FROM remote_host", [], |r| r.get(0))
            .optional()?;
        Ok(match state {
            Some(0) => RemoteOpened::SignedInBefore,
            Some(2) => RemoteOpened::ToTell,
            _ => RemoteOpened::Settled,
        })
    }

    pub fn set_remote_opened(&self, opened: RemoteOpened) -> StoreResult<()> {
        let state: i64 = match opened {
            RemoteOpened::SignedInBefore => 0,
            RemoteOpened::Settled => 1,
            RemoteOpened::ToTell => 2,
        };
        self.conn()
            .execute("UPDATE remote_host SET opened = ?", [state])?;
        Ok(())
    }

    /// Turn Remote off: the host, every grant and everything kept for sync go, in one step.
    pub fn forget_remote_host(&self) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM remote_grants", [])?;
        tx.execute("DELETE FROM remote_host", [])?;
        sync::forget_sync(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// This machine as a client of other hosts, when it is signed in as one.
    pub fn remote_computer(&self) -> StoreResult<Option<RemoteComputerRow>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT server_url, server_id, device_id, name, signed_in_at, email
                 FROM remote_computer",
                [],
                |r| {
                    Ok(RemoteComputerRow {
                        server_url: r.get(0)?,
                        server_id: r.get(1)?,
                        device_id: r.get(2)?,
                        name: r.get(3)?,
                        signed_in_at: r.get(4)?,
                        email: r.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn set_remote_computer(&self, computer: &RemoteComputerRow) -> StoreResult<()> {
        write_remote_computer(&self.conn(), computer)
    }

    /// Sign out as a client. The pairings an earlier version was told to forget go too.
    pub fn forget_remote_computer(&self) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM remote_computer_forgotten", [])?;
        tx.execute("DELETE FROM remote_computer", [])?;
        tx.commit()?;
        Ok(())
    }

    /// The devices this host's person let in, oldest first.
    pub fn remote_grants(&self) -> StoreResult<Vec<RemoteGrantRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, device_id, device_name, scopes, projects, approved_at, device_kind
             FROM remote_grants ORDER BY approved_at, id",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(RemoteGrantRow {
                    id: r.get(0)?,
                    device_id: r.get(1)?,
                    device_name: r.get(2)?,
                    scopes: r.get(3)?,
                    projects: r.get(4)?,
                    approved_at: r.get(5)?,
                    device_kind: r.get(6)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Keep a grant this host's person just approved, in place of any the device had.
    pub fn keep_remote_grant(&self, grant: &RemoteGrantRow) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM remote_grants WHERE device_id = ? OR id = ?",
            params![grant.device_id, grant.id],
        )?;
        tx.execute(
            "INSERT INTO remote_grants
                 (id, device_id, device_name, scopes, projects, approved_at, device_kind)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![
                grant.id,
                grant.device_id,
                grant.device_name,
                grant.scopes,
                grant.projects,
                grant.approved_at,
                grant.device_kind
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Drop every grant but these: what the server still has in force. Only ever drops, so the
    /// server can take a grant away but never add one. Returns how many went.
    pub fn retain_remote_grants(&self, in_force: &[String]) -> StoreResult<usize> {
        let kept: std::collections::HashSet<&str> = in_force.iter().map(String::as_str).collect();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let ids: Vec<String> = tx
            .prepare("SELECT id FROM remote_grants")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut dropped = 0;
        for id in ids.iter().filter(|id| !kept.contains(id.as_str())) {
            dropped += tx.execute("DELETE FROM remote_grants WHERE id = ?", [id])?;
        }
        tx.commit()?;
        Ok(dropped)
    }

    /// Drop one grant, revoked here.
    pub fn drop_remote_grant(&self, id: &str) -> StoreResult<bool> {
        Ok(self
            .conn()
            .execute("DELETE FROM remote_grants WHERE id = ?", [id])?
            > 0)
    }

    pub(crate) fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

const WORKFLOW_RUN_COLUMNS: &str = "id, workflow_id, workflow_name, definition, project_id, \
     workspace_id, workspace_name, inputs, status, requested_by, error, created_at, started_at, \
     ended_at, context";

fn workflow_run_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkflowRunRow> {
    Ok(WorkflowRunRow {
        id: row.get(0)?,
        workflow_id: row.get(1)?,
        workflow_name: row.get(2)?,
        definition: row.get(3)?,
        project_id: row.get(4)?,
        workspace_id: row.get(5)?,
        workspace_name: row.get(6)?,
        inputs: row.get(7)?,
        status: row.get(8)?,
        requested_by: row.get(9)?,
        error: row.get(10)?,
        created_at: row.get(11)?,
        started_at: row.get(12)?,
        ended_at: row.get(13)?,
        context: row.get(14)?,
    })
}

const RUN_COLUMNS: &str = "id, workspace_id, session_id, kind, harness_id, harness_session_id, \
     pty_session_id, launched_by, started_at, ended_at, exit_code, end_reason, collection";

fn run_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RunRow> {
    Ok(RunRow {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        session_id: row.get(2)?,
        kind: row.get(3)?,
        harness_id: row.get(4)?,
        harness_session_id: row.get(5)?,
        pty_session_id: row.get(6)?,
        launched_by: row.get(7)?,
        started_at: row.get(8)?,
        ended_at: row.get(9)?,
        exit_code: row.get(10)?,
        end_reason: row.get(11)?,
        collection: row.get(12)?,
    })
}

const OUTCOME_COLUMNS: &str = "id, project_id, workspace_id, workspace_name, branch, base_branch, \
     task, harnesses, label, labeled_at, ahead_at, ahead_tip, merged_at, pr_number, pr_state, ended, \
     ended_at, began_at, created_at, updated_at";

fn outcome_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<OutcomeRow> {
    Ok(OutcomeRow {
        id: row.get(0)?,
        project_id: row.get(1)?,
        workspace_id: row.get(2)?,
        workspace_name: row.get(3)?,
        branch: row.get(4)?,
        base_branch: row.get(5)?,
        task: row.get(6)?,
        harnesses: row.get(7)?,
        label: row.get(8)?,
        labeled_at: row.get(9)?,
        ahead_at: row.get(10)?,
        ahead_tip: row.get(11)?,
        merged_at: row.get(12)?,
        pr_number: row.get(13)?,
        pr_state: row.get(14)?,
        ended: row.get(15)?,
        ended_at: row.get(16)?,
        began_at: row.get(17)?,
        created_at: row.get(18)?,
        updated_at: row.get(19)?,
    })
}

const MEMORY_COLUMNS: &str = "id, project_id, text, state, author, harness_id, workspace_id, \
     workspace_name, run_id, created_at, updated_at, from_host, conflict_id, conflict_text, \
     conflict_from, conflict_at";

fn memory_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryRow> {
    Ok(MemoryRow {
        id: row.get(0)?,
        project_id: row.get(1)?,
        text: row.get(2)?,
        state: row.get(3)?,
        author: row.get(4)?,
        harness_id: row.get(5)?,
        workspace_id: row.get(6)?,
        workspace_name: row.get(7)?,
        run_id: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
        from_host: row.get(11)?,
        conflict: match (row.get(12)?, row.get(13)?) {
            (Some(id), Some(text)) => Some(MemoryConflict {
                id,
                text,
                from: row.get::<_, Option<String>>(14)?.unwrap_or_default(),
                at: row.get::<_, Option<i64>>(15)?.unwrap_or_default(),
            }),
            _ => None,
        },
    })
}

const EVENT_COLUMNS: &str = "seq, id, schema_version, workspace_id, session_id, run_id, \
     occurred_at, received_at, kind, producer, method, fidelity, source_key, privacy_class, payload";

/// Ids as one JSON array, for `IN (SELECT value FROM json_each(?))`: one parameter however many
/// there are.
fn id_list(ids: &[String]) -> String {
    serde_json::to_string(ids).expect("strings serialise")
}

fn event_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<EventRow> {
    Ok(EventRow {
        seq: row.get(0)?,
        id: row.get(1)?,
        schema_version: row.get(2)?,
        workspace_id: row.get(3)?,
        session_id: row.get(4)?,
        run_id: row.get(5)?,
        occurred_at: row.get(6)?,
        received_at: row.get(7)?,
        kind: row.get(8)?,
        producer: row.get(9)?,
        method: row.get(10)?,
        fidelity: row.get(11)?,
        source_key: row.get(12)?,
        privacy_class: row.get(13)?,
        payload: row.get(14)?,
    })
}

fn project_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectRow> {
    Ok(ProjectRow {
        id: row.get(0)?,
        name: row.get(1)?,
        root_path: row.get(2)?,
    })
}

const WORKSPACE_COLUMNS: &str =
    "id, project_id, kind, name, path, branch, base_branch, status, forgotten";

fn workspace_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkspaceRow> {
    Ok(WorkspaceRow {
        id: row.get(0)?,
        project_id: row.get(1)?,
        kind: row.get(2)?,
        name: row.get(3)?,
        path: row.get(4)?,
        branch: row.get(5)?,
        base_branch: row.get(6)?,
        archived: row.get::<_, String>(7)? == "archived",
        forgotten: row.get::<_, i64>(8)? != 0,
    })
}

const SESSION_COLUMNS: &str = "id, workspace_id, harness_id, model, effort, harness_session_id, \
     title, forked_from, state, exit_code, pty_session_id, started_at, ended_at, \
     COALESCE(began_at, started_at), label";

fn session_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRow> {
    Ok(SessionRow {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        harness_id: row.get(2)?,
        model: row.get(3)?,
        effort: row.get(4)?,
        harness_session_id: row.get(5)?,
        title: row.get(6)?,
        forked_from: row.get(7)?,
        running: row.get::<_, String>(8)? == "running",
        exit_code: row.get(9)?,
        pty_session_id: row.get(10)?,
        started_at: row.get(11)?,
        ended_at: row.get(12)?,
        began_at: row.get(13)?,
        label: row.get(14)?,
    })
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(store: &Store) -> Vec<String> {
        store
            .projects()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect()
    }

    /// This computer as a host and as a client of other hosts are two devices: turning Remote
    /// off as a host leaves the client signed in, and the other way round.
    #[test]
    fn a_database_is_ours_to_open_until_a_newer_yardsort_upgrades_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        let why = || why_not_ours(&path).unwrap();
        assert_eq!(why().as_deref(), Some("the database is gone"));
        assert!(!path.exists(), "asking makes none");
        std::fs::write(&path, "").unwrap();
        assert!(why().unwrap().starts_with("the database is empty"));
        drop(Store::open(&path).unwrap());
        assert_eq!(why(), None);
        let conn = Connection::open(&path).unwrap();
        let newer = MIGRATIONS.len() as u32 + 1;
        conn.pragma_update(None, "user_version", newer).unwrap();
        let why = why().unwrap();
        assert!(why.contains(&format!("schema {newer}")), "{why}");
    }

    #[test]
    fn a_database_that_cannot_be_read_is_an_error_and_not_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        std::fs::write(&path, "not a database ".repeat(100)).unwrap();
        assert!(why_not_ours(&path).is_err());
    }

    #[test]
    fn signing_in_as_a_client_and_turning_the_host_off_leave_each_other_be() {
        let store = Store::in_memory();
        let host = RemoteHostRow {
            server_url: "https://remote.example.com".into(),
            server_id: "server-1".into(),
            host_id: "host-1".into(),
            device_id: "device-host".into(),
            name: "Workstation".into(),
            enabled_at: 1,
            email: Some("ana@example.com".into()),
        };
        let computer = RemoteComputerRow {
            server_url: "https://remote.example.com".into(),
            server_id: "server-1".into(),
            device_id: "device-client".into(),
            name: "Workstation".into(),
            signed_in_at: 2,
            // Each sign-in keeps its own: they need not be the same account.
            email: Some("ana+work@example.com".into()),
        };
        store.set_remote_host(&host).unwrap();
        store.set_remote_computer(&computer).unwrap();
        assert_eq!(store.remote_host().unwrap(), Some(host.clone()));
        assert_eq!(store.remote_computer().unwrap(), Some(computer.clone()));
        store.forget_remote_host().unwrap();
        assert_eq!(store.remote_computer().unwrap(), Some(computer.clone()));

        store.set_remote_host(&host).unwrap();
        store.forget_remote_computer().unwrap();
        assert_eq!(store.remote_computer().unwrap(), None);
        assert_eq!(store.remote_host().unwrap(), Some(host.clone()));

        // One sign-in, from being reached to only reaching and back: never both, never neither.
        store.remote_host_becomes_computer(&computer).unwrap();
        assert_eq!(store.remote_host().unwrap(), None);
        assert_eq!(store.remote_computer().unwrap(), Some(computer));
        store.remote_computer_becomes_host(&host).unwrap();
        assert_eq!(store.remote_computer().unwrap(), None);
        assert_eq!(store.remote_host().unwrap(), Some(host));
    }

    /// Only a sign-in from before is one to move, and signing in again leaves it one.
    #[test]
    fn a_host_from_before_is_moved_once_and_a_new_one_never() {
        let mut conn = Connection::open_in_memory().unwrap();
        let before = MIGRATIONS.len() - 1;
        upgrade(&mut conn, &MIGRATIONS[..before], None).unwrap();
        conn.execute(
            "INSERT INTO remote_host
                 (singleton, server_url, server_id, host_id, device_id, name, enabled_at)
             VALUES (1, 'https://remote.example.com', 'server-1', 'host-1', 'd', 'Desk', 1)",
            [],
        )
        .unwrap();
        upgrade(&mut conn, MIGRATIONS, None).unwrap();
        let store = Store {
            conn: Mutex::new(conn),
        };
        let row = store.remote_host().unwrap().unwrap();
        assert_eq!(store.remote_opened().unwrap(), RemoteOpened::SignedInBefore);
        store.set_remote_host(&row).unwrap();
        assert_eq!(store.remote_opened().unwrap(), RemoteOpened::SignedInBefore);
        store.set_remote_opened(RemoteOpened::ToTell).unwrap();
        assert_eq!(store.remote_opened().unwrap(), RemoteOpened::ToTell);
        store.forget_remote_host().unwrap();
        store.set_remote_host(&row).unwrap();
        assert_eq!(store.remote_opened().unwrap(), RemoteOpened::Settled);
    }

    #[test]
    fn a_project_arrives_with_its_local_workspace() {
        let store = Store::in_memory();
        let project = store.add_project("app", "/code/app").unwrap();

        let workspaces = store.workspaces().unwrap();
        assert_eq!(workspaces.len(), 1);
        assert_eq!(workspaces[0].project_id, project.id);
        assert_eq!(workspaces[0].kind, "local");
        assert_eq!(workspaces[0].path, "/code/app");
        assert_eq!(
            store.workspace(&workspaces[0].id).unwrap(),
            Some(workspaces[0].clone())
        );
    }

    #[test]
    fn a_workspace_remembers_the_task_it_was_started_from_until_it_is_deleted() {
        let store = Store::in_memory();
        let project = store.add_project("app", "/code/app").unwrap();
        let made = store
            .add_worktree(
                &project.id,
                "fix",
                "/trees/fix",
                Some("ys/fix"),
                Some("main"),
            )
            .unwrap();
        let other = store
            .add_worktree(
                &project.id,
                "other",
                "/trees/other",
                Some("ys/other"),
                Some("main"),
            )
            .unwrap();
        let task = |key: &str| WorkspaceTaskRow {
            source: "github".into(),
            repo: "github.com/o/r".into(),
            key: key.into(),
            url: format!("https://github.com/o/r/issues/{}", &key[1..]),
            title: format!("Task {key}"),
        };
        assert!(store.workspace_tasks(&made.id).unwrap().is_empty());

        store.link_task(&made.id, &task("#91")).unwrap();
        store.link_task(&made.id, &task("#91")).unwrap();
        store.link_task(&made.id, &task("#92")).unwrap();
        assert_eq!(
            store.workspace_tasks(&made.id).unwrap(),
            [task("#91"), task("#92")],
            "each once, oldest first"
        );
        assert!(
            store.workspace_tasks(&other.id).unwrap().is_empty(),
            "nothing is written for a workspace made any other way"
        );

        assert!(store.remove_worktree(&made.id).unwrap());
        assert!(store.workspace_tasks(&made.id).unwrap().is_empty());
    }

    #[test]
    fn the_same_root_cannot_be_added_twice() {
        let store = Store::in_memory();
        store.add_project("app", "/code/app").unwrap();
        assert!(store.add_project("again", "/code/app").is_err());
        assert_eq!(
            store.project_by_root("/code/app").unwrap().unwrap().name,
            "app"
        );
        assert_eq!(store.project_by_root("/code/other").unwrap(), None);
    }

    #[test]
    fn projects_keep_insertion_order_until_reordered() {
        let store = Store::in_memory();
        let ids: Vec<_> = ["a", "b", "c"]
            .iter()
            .map(|n| store.add_project(n, &format!("/{n}")).unwrap().id)
            .collect();
        assert_eq!(names(&store), ["a", "b", "c"]);

        store
            .reorder_projects(&[ids[2].clone(), ids[0].clone()])
            .unwrap();
        assert_eq!(
            names(&store),
            ["c", "a", "b"],
            "unmentioned projects go last"
        );

        store.add_project("d", "/d").unwrap();
        assert_eq!(names(&store), ["c", "a", "b", "d"]);
    }

    #[test]
    fn removing_a_project_takes_its_workspaces_along() {
        let store = Store::in_memory();
        let project = store.add_project("app", "/code/app").unwrap();
        assert!(store.remove_project(&project.id, false).unwrap());
        assert!(store.workspaces().unwrap().is_empty());
        assert!(!store.remove_project(&project.id, false).unwrap());
    }

    #[test]
    fn a_project_removed_with_its_history_kept_is_hidden_and_comes_back_whole() {
        let store = Store::in_memory();
        let project = store.add_project("app", "/code/app").unwrap();
        let ws = store
            .add_worktree(
                &project.id,
                "fix",
                "/wt/app/fix",
                Some("ys/fix"),
                Some("main"),
            )
            .unwrap();
        store
            .add_session(&new_session("s1", &ws.id, "pty-1"))
            .unwrap();
        store.add_project("other", "/code/other").unwrap();

        assert!(store.remove_project(&project.id, true).unwrap());
        assert_eq!(names(&store), ["other"]);
        assert!(store
            .workspaces()
            .unwrap()
            .iter()
            .all(|w| w.project_id != project.id));
        assert!(
            store
                .workspace_paths()
                .unwrap()
                .contains(&"/wt/app/fix".to_owned()),
            "still ours"
        );
        assert!(store.project_by_root("/code/app").unwrap().is_none());
        assert_eq!(
            store
                .removed_project_by_root("/code/app")
                .unwrap()
                .unwrap()
                .id,
            project.id
        );
        assert!(
            !store.remove_project(&project.id, true).unwrap(),
            "already hidden"
        );

        assert!(store.revive_project(&project.id).unwrap());
        assert_eq!(
            names(&store),
            ["other", "app"],
            "back at the end, like a new one"
        );
        assert_eq!(
            store
                .workspaces()
                .unwrap()
                .iter()
                .filter(|w| w.project_id == project.id)
                .count(),
            2
        );
        assert_eq!(store.sessions(&ws.id).unwrap().len(), 1, "history intact");
        assert!(!store.revive_project(&project.id).unwrap());
    }

    #[test]
    fn worktrees_list_after_local_in_creation_order_and_local_is_permanent() {
        let store = Store::in_memory();
        let project = store.add_project("app", "/code/app").unwrap();
        let first = store
            .add_worktree(&project.id, "one", "/wt/one", Some("ys/one"), Some("main"))
            .unwrap();
        store
            .add_worktree(&project.id, "two", "/wt/two", Some("ys/two"), Some("main"))
            .unwrap();

        let names: Vec<_> = store
            .workspaces()
            .unwrap()
            .into_iter()
            .map(|w| w.name)
            .collect();
        assert_eq!(names, ["local", "one", "two"]);

        let local = store.workspaces().unwrap().remove(0);
        assert!(
            !store.remove_worktree(&local.id).unwrap(),
            "local cannot be deleted"
        );
        assert!(store.remove_worktree(&first.id).unwrap());
        assert_eq!(store.workspaces().unwrap().len(), 2);
        assert_eq!(store.project(&project.id).unwrap().unwrap().name, "app");
    }

    #[test]
    fn a_worktree_remembers_whether_yardsort_created_its_branch() {
        let store = Store::in_memory();
        let project = store.add_project("app", "/code/app").unwrap();
        let ours = store
            .add_worktree(&project.id, "a", "/wt/a", Some("ys/a"), Some("main"))
            .unwrap();
        let theirs = store
            .add_worktree(&project.id, "b", "/wt/b", Some("feature"), None)
            .unwrap();
        assert_eq!(
            store
                .workspace(&ours.id)
                .unwrap()
                .unwrap()
                .base_branch
                .as_deref(),
            Some("main")
        );
        assert_eq!(
            store.workspace(&theirs.id).unwrap().unwrap().base_branch,
            None
        );
    }

    #[test]
    fn a_folder_can_only_be_one_workspace() {
        let store = Store::in_memory();
        let project = store.add_project("app", "/code/app").unwrap();
        let first = store
            .add_worktree_if_new(&project.id, "wt", "/wt/x", Some("b"))
            .unwrap();
        assert!(first.is_some());
        assert_eq!(
            store
                .add_worktree_if_new(&project.id, "wt", "/wt/x", Some("b"))
                .unwrap(),
            None
        );
        assert!(store
            .add_worktree(&project.id, "again", "/wt/x", Some("b"), None)
            .is_err());
        assert_eq!(store.workspaces().unwrap().len(), 2, "local + one worktree");
    }

    #[test]
    fn upgrading_removes_duplicate_workspaces_left_by_the_adoption_race() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        {
            // A database as version 1 left it: the same worktree recorded twice.
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            conn.execute_batch(
                "INSERT INTO projects VALUES ('p', 'app', '/code/app', 0, 0);
                 INSERT INTO workspaces (id, project_id, kind, name, path, created_at) VALUES
                   ('l', 'p', 'local', 'local', '/code/app', 0),
                   ('a', 'p', 'worktree', 'by-hand', '/wt/by-hand', 1),
                   ('b', 'p', 'worktree', 'by-hand', '/wt/by-hand', 2),
                   ('c', 'p', 'worktree', 'other', '/wt/other', 3);",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        let ids: Vec<_> = store
            .workspaces()
            .unwrap()
            .into_iter()
            .map(|w| w.id)
            .collect();
        assert_eq!(
            ids,
            ["l", "a", "c"],
            "the older of the two duplicates is kept"
        );
    }

    fn worktree(store: &Store) -> WorkspaceRow {
        let project = store.add_project("app", "/code/app").unwrap();
        store
            .add_worktree(&project.id, "fix", "/wt/fix", Some("ys/fix"), Some("main"))
            .unwrap()
    }

    fn new_session<'a>(id: &'a str, workspace_id: &'a str, pty: &'a str) -> NewSession<'a> {
        NewSession {
            id,
            workspace_id,
            harness_id: "claude",
            harness_session_id: Some("h-1"),
            title: "fix the login bug",
            pty_session_id: pty,
            ..Default::default()
        }
    }

    #[test]
    fn a_tracked_pull_request_is_kept_once_per_workspace_and_goes_with_it() {
        let store = Store::in_memory();
        let ws = worktree(&store);
        let other = store
            .add_worktree(
                &ws.project_id,
                "other",
                "/wt/other",
                Some("ys/o"),
                Some("main"),
            )
            .unwrap();
        store.add_session(&new_session("s1", &ws.id, "p1")).unwrap();
        let link = |workspace_id, session_id, number: u32| NewTrackedPullRequest {
            workspace_id,
            session_id,
            repo: "github.com/o/lib",
            number,
            url: if number == 7 {
                "https://github.com/o/lib/pull/7"
            } else {
                "https://github.com/o/lib/pull/8"
            },
            tracked_by: "cli",
        };

        let (first, added) = store.track_pull_request(&link(&ws.id, None, 7)).unwrap();
        assert!(added);
        assert_eq!(first.session_id, None);
        let (again, added) = store
            .track_pull_request(&link(&ws.id, Some("s1"), 7))
            .unwrap();
        assert!(!added, "the same link twice is one row");
        assert_eq!(again.id, first.id);
        assert_eq!(
            again.session_id.as_deref(),
            Some("s1"),
            "a later look knows who"
        );
        store.track_pull_request(&link(&ws.id, None, 8)).unwrap();
        store.track_pull_request(&link(&other.id, None, 7)).unwrap();

        let mine = store.tracked_pull_requests(&ws.id).unwrap();
        assert_eq!(
            mine.iter().map(|row| row.number).collect::<Vec<_>>(),
            [8, 7],
            "newest tracked first"
        );
        assert_eq!(
            store
                .tracked_pull_requests_in_project(&ws.project_id)
                .unwrap()
                .len(),
            3,
            "both workspaces' rows, the shared link once each"
        );

        // The conversation going leaves the row, without it.
        assert!(store.remove_session("s1").unwrap());
        let row = store.tracked_pull_requests(&ws.id).unwrap().pop().unwrap();
        assert_eq!((row.number, row.session_id), (7, None));

        assert!(store
            .untrack_pull_request(&ws.id, "https://github.com/o/lib/pull/8")
            .unwrap());
        assert!(!store.untrack_pull_request(&ws.id, "nothing").unwrap());
        assert!(
            !store.untrack_pull_request(&other.id, &row.id).unwrap(),
            "another workspace's id is not this one's to remove"
        );

        // Forgotten with its history: kept, but not listed.
        store.forget_workspace(&other.id, true).unwrap();
        assert_eq!(
            store
                .tracked_pull_requests_in_project(&ws.project_id)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(store.tracked_pull_requests(&other.id).unwrap().len(), 1);

        assert!(store.remove_worktree(&ws.id).unwrap());
        assert!(store.tracked_pull_requests(&ws.id).unwrap().is_empty());
    }

    #[test]
    fn a_workspace_remembers_what_was_asked_in_order() {
        let store = Store::in_memory();
        let ws = worktree(&store);
        let with_prompt = |id, pty, prompt| NewSession {
            prompt,
            ..new_session(id, &ws.id, pty)
        };
        store
            .add_session(&with_prompt(
                "a",
                "p1",
                Some("Fix the login bug\nand add a test"),
            ))
            .unwrap();
        store.add_session(&with_prompt("b", "p2", None)).unwrap();
        store
            .add_session(&with_prompt("c", "p3", Some("Also update the docs")))
            .unwrap();
        // Resuming the first conversation must not reorder what was asked.
        store.mark_session_running("a", "p4").unwrap();
        assert_eq!(
            store.session_prompts(&ws.id).unwrap(),
            ["Fix the login bug\nand add a test", "Also update the docs"]
        );
    }

    #[test]
    fn a_session_runs_ends_and_runs_again() {
        let store = Store::in_memory();
        let ws = worktree(&store);
        store
            .add_session(&new_session("s1", &ws.id, "pty-1"))
            .unwrap();
        assert!(store.session("s1").unwrap().unwrap().running);

        assert_eq!(
            store
                .end_session_by_pty("pty-1", Some(0))
                .unwrap()
                .as_deref(),
            Some("s1")
        );
        let ended = store.session("s1").unwrap().unwrap();
        assert!(!ended.running);
        assert_eq!(
            (ended.exit_code, ended.pty_session_id.as_deref()),
            (Some(0), None)
        );
        assert!(ended.ended_at.is_some());
        assert_eq!(
            store.end_session_by_pty("pty-1", Some(0)).unwrap(),
            None,
            "only once"
        );

        store.mark_session_running("s1", "pty-2").unwrap();
        let resumed = store.session("s1").unwrap().unwrap();
        assert!(resumed.running && resumed.ended_at.is_none() && resumed.exit_code.is_none());
        assert_eq!(
            resumed.harness_session_id.as_deref(),
            Some("h-1"),
            "same conversation"
        );
    }

    #[test]
    fn sessions_left_running_by_a_dead_app_are_ended_without_an_exit_code() {
        let store = Store::in_memory();
        let ws = worktree(&store);
        store
            .add_session(&new_session("s1", &ws.id, "pty-1"))
            .unwrap();
        store
            .add_session(&new_session("s2", &ws.id, "pty-2"))
            .unwrap();
        store.end_session_by_pty("pty-2", Some(1)).unwrap();

        assert_eq!(store.end_interrupted_sessions(&[]).unwrap(), 1);
        let s1 = store.session("s1").unwrap().unwrap();
        assert!(!s1.running && s1.exit_code.is_none());
        assert_eq!(
            store.session("s2").unwrap().unwrap().exit_code,
            Some(1),
            "left alone"
        );
    }

    /// With the daemon, "the app restarted" no longer means "the conversation is over": a row
    /// whose process is still running must be left alone, or the app would offer to resume a
    /// conversation that never stopped.
    #[test]
    fn a_session_whose_process_outlived_the_app_is_left_running() {
        let store = Store::in_memory();
        let ws = worktree(&store);
        store
            .add_session(&new_session("still-going", &ws.id, "pty-1"))
            .unwrap();
        store
            .add_session(&new_session("really-gone", &ws.id, "pty-2"))
            .unwrap();

        let alive = vec!["pty-1".to_owned()];
        assert_eq!(store.end_interrupted_sessions(&alive).unwrap(), 1);

        let kept = store.session("still-going").unwrap().unwrap();
        assert!(kept.running, "its agent is still working");
        assert_eq!(kept.pty_session_id.as_deref(), Some("pty-1"));
        assert!(!store.session("really-gone").unwrap().unwrap().running);
    }

    #[test]
    fn sessions_are_listed_newest_first_and_go_with_their_workspace() {
        let store = Store::in_memory();
        let ws = worktree(&store);
        store
            .add_session(&new_session("old", &ws.id, "p1"))
            .unwrap();
        store
            .add_session(&NewSession {
                forked_from: Some("old"),
                ..new_session("new", &ws.id, "p2")
            })
            .unwrap();
        let ids: Vec<_> = store
            .sessions(&ws.id)
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(ids, ["new", "old"]);

        assert!(store.remove_session("old").unwrap());
        assert_eq!(
            store.session("new").unwrap().unwrap().forked_from,
            None,
            "the link is cleared"
        );

        store.remove_worktree(&ws.id).unwrap();
        assert!(store.sessions(&ws.id).unwrap().is_empty());
    }

    #[test]
    fn a_conversation_keeps_the_label_it_is_given_apart_from_its_title() {
        let store = Store::in_memory();
        let ws = worktree(&store);
        store.add_session(&new_session("s", &ws.id, "p1")).unwrap();
        let title = store.session("s").unwrap().unwrap().title;
        assert_eq!(store.session("s").unwrap().unwrap().label, "");

        assert!(store.set_session_label("s", "reviewer").unwrap());
        let row = store.session("s").unwrap().unwrap();
        assert_eq!((row.label.as_str(), row.title), ("reviewer", title));
        store.mark_session_running("s", "p2").unwrap();
        assert_eq!(
            store.session("s").unwrap().unwrap().label,
            "reviewer",
            "a resume keeps it"
        );

        assert!(store.set_session_label("s", "").unwrap());
        assert_eq!(store.session("s").unwrap().unwrap().label, "");
        assert!(!store.set_session_label("gone", "x").unwrap());
    }

    #[test]
    fn workspaces_can_be_renamed_and_archived_but_local_cannot() {
        let store = Store::in_memory();
        let ws = worktree(&store);
        assert!(store.rename_workspace(&ws.id, "login fix").unwrap());
        assert!(store.set_workspace_archived(&ws.id, true).unwrap());
        let row = store.workspace(&ws.id).unwrap().unwrap();
        assert_eq!((row.name.as_str(), row.archived), ("login fix", true));

        let all = store.workspaces().unwrap();
        assert_eq!(all.last().unwrap().id, ws.id, "archived ones sort last");
        let local = all.iter().find(|w| w.kind == "local").unwrap();
        assert!(!store.rename_workspace(&local.id, "x").unwrap());
        assert!(!store.set_workspace_archived(&local.id, true).unwrap());
    }

    #[test]
    fn a_forgotten_workspace_is_hidden_and_its_history_waits_for_an_import() {
        let store = Store::in_memory();
        let ws = worktree(&store);
        store
            .add_session(&new_session("s1", &ws.id, "pty-1"))
            .unwrap();

        assert!(store.forget_workspace(&ws.id, true).unwrap());
        assert!(store.workspaces().unwrap().iter().all(|w| w.id != ws.id));
        assert!(
            store.workspace_paths().unwrap().contains(&ws.path),
            "still ours"
        );
        assert!(store.workspace(&ws.id).unwrap().unwrap().forgotten);
        assert_eq!(store.sessions(&ws.id).unwrap().len(), 1, "history kept");
        assert!(!store
            .add_worktree_if_new("p", "x", &ws.path, None)
            .unwrap()
            .is_some());

        let found = store.forgotten_workspace_at(&ws.path).unwrap().unwrap();
        assert_eq!(found.id, ws.id);
        assert!(store.revive_workspace(&ws.id, Some("other")).unwrap());
        let back = store.workspace(&ws.id).unwrap().unwrap();
        assert!(!back.forgotten && !back.archived);
        assert_eq!(back.branch.as_deref(), Some("other"));
        assert!(store.forgotten_workspace_at(&ws.path).unwrap().is_none());

        assert!(store.forget_workspace(&ws.id, false).unwrap());
        assert!(store.workspace(&ws.id).unwrap().is_none());
        assert!(
            store.sessions(&ws.id).unwrap().is_empty(),
            "history dropped with it"
        );

        let local = store.workspaces().unwrap().remove(0);
        assert_eq!(local.kind, "local");
        assert!(!store.forget_workspace(&local.id, true).unwrap());
        assert!(!store.forget_workspace(&local.id, false).unwrap());
    }

    #[test]
    fn ui_state_upserts() {
        let store = Store::in_memory();
        store.set_ui_state("selected", "a").unwrap();
        store.set_ui_state("selected", "b").unwrap();
        store.set_ui_state("expanded", "[]").unwrap();
        let state = store.ui_state().unwrap();
        assert_eq!(state["selected"], "b");
        assert_eq!(state.len(), 2);
    }

    /// A database from the version before step outcomes has no `outcome` column. Opening it
    /// adds the column, and a step that was already there still reads as having none.
    #[test]
    fn a_run_saved_before_step_outcomes_still_opens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        {
            let mut conn = Connection::open(&path).unwrap();
            // The schema as it was before 0029_workflow_step_outcome. 0001 is index 0,
            // so that migration is index 28. A later migration must not become part of
            // the old database this test opens.
            assert!(MIGRATIONS[28].contains("workflow_step_runs ADD COLUMN outcome"));
            upgrade(&mut conn, &MIGRATIONS[..28], None).unwrap();
            conn.execute(
                "INSERT INTO workflow_runs
                 (id, workflow_id, workflow_name, definition, workspace_name, inputs, status,
                  requested_by, created_at)
                 VALUES ('run-old', 'demo', 'Demo',
                         'id: demo
name: Demo
version: 1
trigger:
  kind: manual
steps:
  - id: ping
    action: notify
    title: Hi
', 'fix', '{}', 'succeeded', 'cli', 1)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO workflow_step_runs (run_id, step_id, position, action, status)
                 VALUES ('run-old', 'ping', 0, 'notify', 'succeeded')",
                [],
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        let run = store.workflow_run("run-old").unwrap().unwrap();
        assert_eq!(run.status, "succeeded");
        let steps = store.workflow_steps("run-old").unwrap();
        assert_eq!(steps[0].step_id, "ping");
        assert_eq!(steps[0].outcome, None);
    }

    /// 0030 is index 29. A database that has every migration before it still opens, and a run
    /// saved then has no artifacts.
    #[test]
    fn a_run_saved_before_artifacts_still_opens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        {
            let mut conn = Connection::open(&path).unwrap();
            assert!(MIGRATIONS[29].contains("CREATE TABLE workflow_artifacts"));
            upgrade(&mut conn, &MIGRATIONS[..29], None).unwrap();
            conn.execute(
                "INSERT INTO workflow_runs
                 (id, workflow_id, workflow_name, definition, workspace_name, inputs, status,
                  requested_by, created_at)
                 VALUES ('run-old', 'demo', 'Demo', 'id: demo\n', 'fix', '{}', 'succeeded',
                         'cli', 1)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO workflow_step_runs (run_id, step_id, position, action, status)
                 VALUES ('run-old', 'ping', 0, 'notify', 'succeeded')",
                [],
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.workflow_run("run-old").unwrap().unwrap().status,
            "succeeded"
        );
        assert_eq!(store.workflow_steps("run-old").unwrap()[0].step_id, "ping");
        assert!(store.workflow_artifacts("run-old").unwrap().is_empty());
    }

    /// 0031 is index 30. A database that has every migration before it still opens, and it has
    /// no approval decisions until someone records one.
    #[test]
    fn a_run_saved_before_approval_decisions_still_opens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        {
            let mut conn = Connection::open(&path).unwrap();
            assert!(MIGRATIONS[30].contains("CREATE TABLE workflow_approval_decisions"));
            // 0037 adds nullable device columns and an empty actions table, 0039 two
            // nullable columns to the notice outbox, 0040 an empty table of the pull
            // requests runs made, 0041 three columns with defaults to schedules and an empty
            // table of the workspaces schedules made, 0042 a column with a default to sessions,
            // 0043 sync's three empty tables, 0044 six nullable columns to memory entries,
            // 0045 an empty table of other hosts' workspaces, 0046 an empty table of
            // notifications, 0047 a nullable email to the Remote sign-ins, 0048 a SQL
            // trigger that removes a deleted workspace's triggers, 0049 a column with a default
            // to sessions, 0050 Remote's own columns for one sign-in, and 0051 an empty table of
            // messages waiting for a busy agent.
            assert_eq!(MIGRATIONS.len(), 51);
            upgrade(&mut conn, &MIGRATIONS[..30], None).unwrap();
            conn.execute(
                "INSERT INTO workflow_runs
                 (id, workflow_id, workflow_name, definition, workspace_name, inputs, status,
                  requested_by, created_at)
                 VALUES ('run-old', 'demo', 'Demo', 'id: demo\n', 'fix', '{}', 'running', 'cli', 1)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO workflow_step_runs
                 (run_id, step_id, position, action, status)
                 VALUES ('run-old', 'sign-off', 0, 'approve', 'waiting')",
                [],
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.workflow_run("run-old").unwrap().unwrap().status,
            "running"
        );
        assert!(store
            .workflow_approval("run-old", "sign-off")
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .record_workflow_approval("run-old", "sign-off", "approved", None, "ada", None)
                .unwrap(),
            ApprovalWrite::Recorded
        );
        assert_eq!(
            store
                .record_workflow_approval(
                    "run-old",
                    "sign-off",
                    "rejected",
                    Some("no"),
                    "ada",
                    None
                )
                .unwrap(),
            ApprovalWrite::AlreadyDecided
        );
        store
            .finish_workflow_run("run-old", "failed", Some("stopped"))
            .unwrap();
        assert!(matches!(
            store
                .record_workflow_approval("run-old", "sign-off", "approved", None, "ada", None)
                .unwrap(),
            ApprovalWrite::RunEnded { .. }
        ));
    }

    /// 0048 is index 47. A trigger an earlier version left without a workspace, and its
    /// history, are still there after the upgrade: Edit… can give it another workspace.
    #[test]
    fn a_trigger_left_without_a_workspace_before_0048_keeps_it_and_its_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        {
            let mut conn = Connection::open(&path).unwrap();
            assert!(MIGRATIONS[47].contains("BEFORE DELETE ON workspaces"));
            upgrade(&mut conn, &MIGRATIONS[..47], None).unwrap();
            conn.execute_batch(
                "INSERT INTO projects (id, name, root_path, sort_order, created_at)
                 VALUES ('p', 'app', '/tmp/app', 0, 1);
                 INSERT INTO triggers (id, name, project_id, workspace_id, workspace_name,
                                       events, target_kind, target_id, since, created_by,
                                       created_at, updated_at)
                 VALUES ('t-old', 'Tell', 'p', NULL, 'fix', '[\"workspace.done\"]',
                         'workflow', 'tell', 1, 'app', 1, 1);
                 INSERT INTO trigger_fires (id, trigger_id, subject, event, first_at, due_at,
                                            outcome)
                 VALUES ('f-old', 't-old', 'workspace:w', 'workspace.done', 1, 1, 'skipped');",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        let kept = store
            .trigger("t-old")
            .unwrap()
            .expect("the trigger is kept");
        assert_eq!(kept.workspace_id, None);
        assert_eq!(store.trigger_fires("t-old", 10).unwrap().len(), 1);
    }

    /// 0032 is index 31. A database that already has approval decisions still opens. The
    /// rounds column arrives at the old count, and there is no wait until one is opened.
    #[test]
    fn a_run_saved_before_human_waits_still_opens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        {
            let mut conn = Connection::open(&path).unwrap();
            assert!(MIGRATIONS[31].contains("CREATE TABLE workflow_waits"));
            assert!(MIGRATIONS[31].contains("code_rounds"));
            // 0037 adds nullable device columns and an empty actions table, 0039 two
            // nullable columns to the notice outbox, 0040 an empty table of the pull
            // requests runs made, 0041 three columns with defaults to schedules and an empty
            // table of the workspaces schedules made, 0042 a column with a default to sessions,
            // 0043 sync's three empty tables, 0044 six nullable columns to memory entries,
            // 0045 an empty table of other hosts' workspaces, 0046 an empty table of
            // notifications, 0047 a nullable email to the Remote sign-ins, 0048 a SQL
            // trigger that removes a deleted workspace's triggers, 0049 a column with a default
            // to sessions, 0050 Remote's own columns for one sign-in, and 0051 an empty table of
            // messages waiting for a busy agent.
            assert_eq!(MIGRATIONS.len(), 51);
            upgrade(&mut conn, &MIGRATIONS[..31], None).unwrap();
            conn.execute(
                "INSERT INTO workflow_runs
                 (id, workflow_id, workflow_name, definition, workspace_name, inputs, status,
                  requested_by, created_at)
                 VALUES ('run-old', 'demo', 'Demo', 'id: demo\n', 'fix', '{}', 'running', 'cli', 1)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO workflow_step_runs
                 (run_id, step_id, position, action, status)
                 VALUES ('run-old', 'sign-off', 0, 'approve', 'waiting')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO workflow_approval_decisions
                 (run_id, step_id, code_salt, code_hash)
                 VALUES ('run-old', 'sign-off', X'01', X'02')",
                [],
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.workflow_run("run-old").unwrap().unwrap().status,
            "running"
        );
        let rounds: i64 = store
            .conn()
            .query_row(
                "SELECT code_rounds FROM workflow_approval_decisions
                 WHERE run_id = 'run-old' AND step_id = 'sign-off'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(rounds, i64::from(crate::workflow::code::LEGACY_ROUNDS));
        assert!(store.workflow_waits_unapplied().unwrap().is_empty());
        assert!(store
            .open_workflow_wait(
                "run-old",
                "sign-off",
                "approval",
                "your approval",
                "Approve, reject, or request changes.",
                None,
                "[]",
                "{}",
            )
            .unwrap());
        assert_eq!(store.workflow_waits_unapplied().unwrap().len(), 1);
    }

    #[test]
    fn a_code_hashed_at_the_old_round_count_still_decides() {
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        let salt = b"legacy-salt-bytes";
        let hash =
            crate::workflow::code::digest(b"ABCD2345", salt, crate::workflow::code::LEGACY_ROUNDS)
                .expect("legacy rounds");
        store
            .conn()
            .execute(
                "INSERT INTO workflow_approval_decisions
                 (run_id, step_id, code_salt, code_hash, code_rounds, attempts)
                 VALUES ('run-1', 'sign-off', ?1, ?2, ?3, 0)",
                params![
                    salt.to_vec(),
                    hash.to_vec(),
                    i64::from(crate::workflow::code::LEGACY_ROUNDS)
                ],
            )
            .unwrap();
        assert_eq!(
            store
                .record_workflow_approval(
                    "run-1",
                    "sign-off",
                    "approved",
                    None,
                    "ada",
                    Some("abcd2345"),
                )
                .unwrap(),
            ApprovalWrite::Recorded
        );
    }

    #[test]
    fn a_round_count_other_than_the_two_known_ones_is_refused() {
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        for rounds in [0_i64, 1] {
            store
                .conn()
                .execute("DELETE FROM workflow_approval_decisions", [])
                .unwrap();
            store
                .conn()
                .execute(
                    "INSERT INTO workflow_approval_decisions
                     (run_id, step_id, code_salt, code_hash, code_rounds, attempts)
                     VALUES ('run-1', 'sign-off', X'11', X'22', ?1, 0)",
                    params![rounds],
                )
                .unwrap();
            assert_eq!(
                store
                    .record_workflow_approval(
                        "run-1",
                        "sign-off",
                        "approved",
                        None,
                        "ada",
                        Some("ABCD2345"),
                    )
                    .unwrap(),
                ApprovalWrite::CodeUnusable
            );
            let attempts: i64 = store
                .conn()
                .query_row(
                    "SELECT attempts FROM workflow_approval_decisions WHERE run_id = 'run-1'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(attempts, 0, "rounds {rounds} must not burn a try");
        }
    }

    #[test]
    fn a_reissue_keeps_wrong_tries_until_a_new_code_is_asked_for() {
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        store
            .conn()
            .execute(
                "INSERT INTO workflow_approval_decisions
                 (run_id, step_id, code_salt, code_hash, code_rounds, attempts)
                 VALUES ('run-1', 'sign-off', X'00', X'00', ?1, 5)",
                params![i64::from(crate::workflow::code::ROUNDS)],
            )
            .unwrap();
        let (code, salt, hash) = crate::workflow::code::issue();
        assert!(store
            .save_approval_code("run-1", "sign-off", &code, &salt, &hash, false)
            .unwrap()
            .is_some());
        assert!(store.approval_code_locked("run-1", "sign-off").unwrap());
        let attempts = |store: &Store| -> i64 {
            store
                .conn()
                .query_row(
                    "SELECT attempts FROM workflow_approval_decisions WHERE run_id = 'run-1'",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        };
        assert_eq!(attempts(&store), 5);
        assert!(store
            .save_approval_code("run-1", "sign-off", &code, &salt, &hash, true)
            .unwrap()
            .is_some());
        assert_eq!(attempts(&store), 0);
        assert!(!store.approval_code_locked("run-1", "sign-off").unwrap());
    }

    #[test]
    fn a_clarification_lives_on_the_same_wait_until_it_is_answered() {
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        assert!(store
            .open_workflow_wait(
                "run-1",
                "ask",
                crate::workflow::waits::KIND_QUESTION,
                crate::workflow::waits::BLOCKED_QUESTION,
                crate::workflow::waits::ACTION_QUESTION,
                Some("Which name?"),
                "[\"plan\"]",
                "{\"stepId\":\"ask\"}",
            )
            .unwrap());
        let open = crate::workflow::waits::list_open(&store).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].blocked_on, "your answer");
        assert_eq!(open[0].blocked_line(), "Blocked: waiting for your answer.");
        assert_eq!(open[0].prompt.as_deref(), Some("Which name?"));
        assert_eq!(open[0].artifact_refs, vec!["plan".to_owned()]);
        store
            .conn()
            .execute(
                "INSERT INTO workflow_step_runs
                 (run_id, step_id, position, action, status)
                 VALUES ('run-1', 'ask', 1, 'wait_session', 'waiting')",
                [],
            )
            .unwrap();
        assert_eq!(
            store
                .answer_workflow_wait("run-1", "ask", "  ", "ada", None)
                .unwrap(),
            crate::workflow::waits::AnswerWrite::Missing
        );
        assert_eq!(
            store
                .answer_workflow_wait("run-1", "ask", "Ship it", "ada", None)
                .unwrap(),
            crate::workflow::waits::AnswerWrite::Recorded
        );
        assert!(crate::workflow::waits::list_open(&store)
            .unwrap()
            .is_empty());
        assert_eq!(
            store
                .answer_workflow_wait("run-1", "ask", "Again", "ada", None)
                .unwrap(),
            crate::workflow::waits::AnswerWrite::AlreadyAnswered
        );
        let kept = store.workflow_wait("run-1", "ask").unwrap().unwrap();
        assert_eq!(kept.answer.as_deref(), Some("Ship it"));
        assert!(kept.applied_at.is_none());
    }

    #[test]
    fn an_answer_from_a_terminal_needs_the_code_and_a_waiting_step() {
        use crate::workflow::waits::AnswerWrite;
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        store
            .conn()
            .execute(
                "INSERT INTO workflow_step_runs
                 (run_id, step_id, position, action, status)
                 VALUES ('run-1', 'ask', 1, 'wait_session', 'failed')",
                [],
            )
            .unwrap();
        store
            .open_workflow_wait(
                "run-1",
                "ask",
                crate::workflow::waits::KIND_QUESTION,
                crate::workflow::waits::BLOCKED_QUESTION,
                crate::workflow::waits::ACTION_QUESTION,
                Some("Which name?"),
                "[]",
                "{}",
            )
            .unwrap();
        assert_eq!(
            crate::workflow::waits::answer_with_code(&store, "run-1", "ask", "Ship", "ada", "nope")
                .unwrap(),
            AnswerWrite::NotWaiting
        );
        store
            .conn()
            .execute(
                "UPDATE workflow_step_runs SET status = 'waiting' WHERE step_id = 'ask'",
                [],
            )
            .unwrap();
        assert_eq!(
            crate::workflow::waits::answer_with_code(&store, "run-1", "ask", "Ship", "ada", "nope")
                .unwrap(),
            AnswerWrite::NoCode
        );
        let code = store.begin_answer_code("run-1", "ask").unwrap().unwrap();
        assert_eq!(
            crate::workflow::waits::answer_with_code(&store, "run-1", "ask", "Ship", "ada", "nope")
                .unwrap(),
            AnswerWrite::WrongCode
        );
        assert_eq!(
            crate::workflow::waits::answer_with_code(&store, "run-1", "ask", "Ship", "ada", &code)
                .unwrap(),
            AnswerWrite::Recorded
        );
        store
            .conn()
            .execute(
                "INSERT INTO workflow_clarification_rounds
                 (run_id, step_id, round, questions, answer, asked_at, answered_at)
                 VALUES ('run-1', 'ask', 1, '[]', 'Ship', 1, 2)",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "UPDATE workflow_runs SET status = 'cancelled' WHERE id = 'run-1'",
                [],
            )
            .unwrap();
        assert!(!store
            .claim_clarification_answer("run-1", "ask", 1, "note")
            .unwrap());
    }

    #[test]
    fn a_claim_refuses_a_step_that_is_no_longer_waiting() {
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        store
            .conn()
            .execute(
                "INSERT INTO workflow_step_runs
                 (run_id, step_id, position, action, status)
                 VALUES ('run-1', 'ask', 1, 'wait_session', 'waiting')",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_clarification_rounds
                 (run_id, step_id, round, questions, answer, asked_at, answered_at)
                 VALUES ('run-1', 'ask', 1, '[]', 'Ship', 1, 2)",
                [],
            )
            .unwrap();
        store
            .open_workflow_wait(
                "run-1",
                "ask",
                crate::workflow::waits::KIND_QUESTION,
                crate::workflow::waits::BLOCKED_QUESTION,
                crate::workflow::waits::ACTION_QUESTION,
                Some("Which name?"),
                "[]",
                "{}",
            )
            .unwrap();
        store
            .conn()
            .execute(
                "UPDATE workflow_waits SET answer = 'Ship' WHERE step_id = 'ask'",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "UPDATE workflow_step_runs SET status = 'failed' WHERE step_id = 'ask'",
                [],
            )
            .unwrap();
        assert!(!store
            .claim_clarification_answer("run-1", "ask", 1, "note")
            .unwrap());
        let applied: Option<i64> = store
            .conn()
            .query_row(
                "SELECT applied_at FROM workflow_clarification_rounds WHERE step_id = 'ask'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(applied.is_none());
    }

    #[test]
    fn merged_rewind_notes_keep_each_steps_attempt_and_clarifications_are_archived() {
        let store = Store::in_memory();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_runs
                 (id, workflow_id, workflow_name, definition, workspace_name, inputs, status,
                  requested_by, created_at)
                 VALUES ('run-1', 'demo', 'Demo', 'id: demo\n', 'fix', '{}', 'running', 'cli', 1)",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_step_runs
                 (run_id, step_id, position, action, status, attempts)
                 VALUES ('run-1', 'plan', 0, 'notify', 'succeeded', 1),
                        ('run-1', 'left', 1, 'run_test', 'failed', 2),
                        ('run-1', 'right', 2, 'run_test', 'failed', 5)",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_clarification_rounds
                 (run_id, step_id, round, questions, answer, asked_at)
                 VALUES ('run-1', 'left', 1, '[{\"prompt\":\"Which?\"}]', 'Ada', 1)",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_clarification_summaries
                 (run_id, step_id, summary, recorded_at)
                 VALUES ('run-1', 'left', 'Use Ada', 2)",
                [],
            )
            .unwrap();
        let notes = [
            NewWorkflowArtifact {
                name: "failure-left".into(),
                source: "verdict".into(),
                detail: None,
                body: "left broke".into(),
                truncated: false,
            },
            NewWorkflowArtifact {
                name: "failure-right".into(),
                source: "verdict".into(),
                detail: None,
                body: "right broke".into(),
                truncated: false,
            },
        ];
        assert!(store
            .rewind_workflow(
                "run-1",
                "left",
                &[StepStatus::Failed],
                2,
                &["plan".into(), "left".into(), "right".into()],
                &notes,
            )
            .unwrap());
        let artifacts = store.workflow_artifacts("run-1").unwrap();
        let attempt = |name: &str| {
            artifacts
                .iter()
                .find(|artifact| artifact.name == name)
                .unwrap()
                .attempt
        };
        assert_eq!(attempt("failure-left"), 2);
        assert_eq!(attempt("failure-right"), 5);
        assert!(store
            .clarification_rounds("run-1", "left")
            .unwrap()
            .is_empty());
        let (attempt, questions, answer): (i64, String, String) = store
            .conn()
            .query_row(
                "SELECT attempt, questions, answer FROM workflow_clarification_history
                 WHERE run_id = 'run-1' AND step_id = 'left'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(attempt, 2);
        assert!(questions.contains("Which?"));
        assert_eq!(answer, "Ada");
        let summary: String = store
            .conn()
            .query_row(
                "SELECT summary FROM workflow_clarification_summary_history
                 WHERE run_id = 'run-1' AND step_id = 'left' AND attempt = 2",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(summary, "Use Ada");
    }

    fn waiting_approval(store: &Store, run_id: &str) {
        store
            .conn()
            .execute(
                "INSERT INTO workflow_runs
                 (id, workflow_id, workflow_name, definition, workspace_name, inputs, status,
                  requested_by, created_at)
                 VALUES (?1, 'demo', 'Demo', 'id: demo\n', 'fix', '{}', 'running', 'cli', 1)",
                [run_id],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_step_runs
                 (run_id, step_id, position, action, status)
                 VALUES (?1, 'sign-off', 0, 'approve', 'waiting')",
                [run_id],
            )
            .unwrap();
    }

    #[test]
    fn a_rewind_applies_once_and_a_restart_does_not_recount_it() {
        let store = Store::in_memory();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_runs
                 (id, workflow_id, workflow_name, definition, workspace_name, inputs, status,
                  requested_by, created_at)
                 VALUES ('run-1', 'demo', 'Demo', 'id: demo\n', 'fix', '{}', 'running', 'cli', 1)",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_step_runs
                 (run_id, step_id, position, action, status, attempts)
                 VALUES ('run-1', 'plan', 0, 'notify', 'succeeded', 1),
                        ('run-1', 'sign-off', 1, 'approve', 'waiting', 1),
                        ('run-1', 'implement', 2, 'notify', 'pending', 0)",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_approval_decisions
                 (run_id, step_id, decision, feedback, actor, decided_at, code_salt, code_hash)
                 VALUES ('run-1', 'sign-off', 'changes_requested', 'shorter', 'ada', 5, x'00', x'11')",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_waits
                 (run_id, step_id, kind, blocked_on, action_needed, created_at)
                 VALUES ('run-1', 'sign-off', 'approval', 'your approval', 'Decide.', 5)",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_artifacts
                 (run_id, name, step_id, source, body, truncated, updated_at, attempt)
                 VALUES ('run-1', 'failure-verify', 'verify', 'verdict', 'old report', 0, 1, 1)",
                [],
            )
            .unwrap();
        let feedback = NewWorkflowArtifact {
            name: "changes-sign-off".into(),
            source: "decision".into(),
            detail: None,
            body: "shorter".into(),
            truncated: false,
        };
        // `verify` wrote the old report. It is one of the steps this rewind runs
        // again, so that report leaves the table a later pass reads.
        let steps = vec![
            "plan".into(),
            "sign-off".into(),
            "implement".into(),
            "verify".into(),
        ];
        assert!(store
            .rewind_workflow(
                "run-1",
                "sign-off",
                &[StepStatus::Waiting],
                1,
                &steps,
                std::slice::from_ref(&feedback),
            )
            .unwrap());
        // A restart applies the same plan again and must not add another attempt or version.
        assert!(!store
            .rewind_workflow(
                "run-1",
                "sign-off",
                &[StepStatus::Waiting],
                1,
                &steps,
                std::slice::from_ref(&feedback),
            )
            .unwrap());
        let rows = store.workflow_steps("run-1").unwrap();
        for id in ["plan", "sign-off", "implement"] {
            let row = rows.iter().find(|row| row.step_id == id).unwrap();
            assert_eq!(row.status, "pending", "{id}");
            assert!(row.outcome.is_none(), "{id}");
        }
        assert_eq!(
            rows.iter()
                .find(|row| row.step_id == "plan")
                .unwrap()
                .attempts,
            1
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.step_id == "sign-off")
                .unwrap()
                .attempts,
            1
        );
        assert!(store
            .workflow_approval("run-1", "sign-off")
            .unwrap()
            .is_none());
        assert!(store.workflow_wait("run-1", "sign-off").unwrap().is_none());
        let current = store.workflow_artifacts("run-1").unwrap();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].name, "changes-sign-off");
        assert_eq!(current[0].body, "shorter");
        assert_eq!(current[0].attempt, 1);
        assert!(
            current.iter().all(|row| row.name != "failure-verify"),
            "an earlier failure must not be handed out again"
        );
        let retired: String = store
            .conn()
            .query_row(
                "SELECT body FROM workflow_artifact_versions
                 WHERE run_id = 'run-1' AND name = 'failure-verify'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(retired, "old report");
        let history: (String, String, String) = store
            .conn()
            .query_row(
                "SELECT decision, actor, feedback FROM workflow_approval_history
                 WHERE run_id = 'run-1' AND step_id = 'sign-off'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            history,
            ("changes_requested".into(), "ada".into(), "shorter".into())
        );
        let versions: i64 = store
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM workflow_artifact_versions
                 WHERE run_id = 'run-1' AND name = 'changes-sign-off'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(versions, 1);

        // The next entry counts once. A crash while it is running does not count again.
        assert!(store
            .move_workflow_step(
                "run-1",
                "sign-off",
                &[StepStatus::Pending],
                StepStatus::Waiting,
                None,
                None,
                None,
                false,
            )
            .unwrap());
        assert!(!store
            .move_workflow_step(
                "run-1",
                "sign-off",
                &[StepStatus::Pending],
                StepStatus::Waiting,
                None,
                None,
                None,
                false,
            )
            .unwrap());
        assert!(store
            .move_workflow_step(
                "run-1",
                "sign-off",
                &[StepStatus::Waiting],
                StepStatus::Running,
                None,
                None,
                None,
                false,
            )
            .unwrap());
        assert!(store
            .move_workflow_step(
                "run-1",
                "sign-off",
                &[StepStatus::Running],
                StepStatus::Failed,
                None,
                Some("Yardsort stopped while this step was running."),
                None,
                false,
            )
            .unwrap());
        let again = store.workflow_steps("run-1").unwrap();
        let sign = again.iter().find(|row| row.step_id == "sign-off").unwrap();
        assert_eq!(sign.attempts, 2);
        assert_eq!(sign.status, "failed");

        // A later attempt keeps the earlier body.
        store
            .conn()
            .execute(
                "UPDATE workflow_step_runs SET status = 'waiting', attempts = 2
                 WHERE run_id = 'run-1' AND step_id = 'sign-off'",
                [],
            )
            .unwrap();
        let later = NewWorkflowArtifact {
            body: "name the cases".into(),
            ..feedback
        };
        assert!(store
            .rewind_workflow(
                "run-1",
                "sign-off",
                &[StepStatus::Waiting],
                2,
                &steps,
                std::slice::from_ref(&later),
            )
            .unwrap());
        let kept: Vec<(i64, String)> = {
            let conn = store.conn();
            let mut stmt = conn
                .prepare(
                    "SELECT attempt, body FROM workflow_artifact_versions
                     WHERE run_id = 'run-1' AND name = 'changes-sign-off' ORDER BY attempt",
                )
                .unwrap();
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert_eq!(
            kept,
            vec![(1, "shorter".into()), (2, "name the cases".into())]
        );
        assert_eq!(
            store.workflow_artifacts("run-1").unwrap()[0].body,
            "name the cases"
        );
    }

    #[test]
    fn a_repeated_attempt_updates_the_kept_version() {
        let store = Store::in_memory();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_runs
                 (id, workflow_id, workflow_name, definition, workspace_name, inputs, status,
                  requested_by, created_at)
                 VALUES ('run-1', 'demo', 'Demo', 'id: demo\n', 'fix', '{}', 'running', 'cli', 1)",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_step_runs
                 (run_id, step_id, position, action, status, attempts)
                 VALUES ('run-1', 'draft', 0, 'notify', 'running', 1)",
                [],
            )
            .unwrap();
        let artifact = |body: &str| NewWorkflowArtifact {
            name: "spec".into(),
            source: "text".into(),
            detail: None,
            body: body.into(),
            truncated: false,
        };
        store
            .replace_step_artifacts("run-1", "draft", &[artifact("one")])
            .unwrap();
        store
            .replace_step_artifacts("run-1", "draft", &[artifact("two")])
            .unwrap();
        let kept: String = store
            .conn()
            .query_row(
                "SELECT body FROM workflow_artifact_versions
                 WHERE run_id = 'run-1' AND name = 'spec' AND attempt = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(kept, "two");
        assert_eq!(store.workflow_artifacts("run-1").unwrap()[0].body, "two");
    }

    #[test]
    fn a_forward_failure_moves_the_step_and_writes_the_note_together() {
        let store = Store::in_memory();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_runs
                 (id, workflow_id, workflow_name, definition, workspace_name, inputs, status,
                  requested_by, created_at)
                 VALUES ('run-1', 'demo', 'Demo', 'id: demo\n', 'fix', '{}', 'running', 'cli', 1)",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_step_runs
                 (run_id, step_id, position, action, status, attempts)
                 VALUES ('run-1', 'verify', 0, 'run_test', 'waiting', 1)",
                [],
            )
            .unwrap();
        let note = NewWorkflowArtifact {
            name: "failure-verify".into(),
            source: "verdict".into(),
            detail: None,
            body: "login broke".into(),
            truncated: false,
        };
        assert!(!store
            .move_workflow_step_leaving(
                "run-1",
                "verify",
                &[StepStatus::Pending],
                StepStatus::Succeeded,
                Some(r#"{"verdict":"failed"}"#),
                Some("The test failed."),
                None,
                false,
                std::slice::from_ref(&note),
            )
            .unwrap());
        let still = store.workflow_steps("run-1").unwrap();
        assert_eq!(still[0].status, "waiting");
        assert!(store.workflow_artifacts("run-1").unwrap().is_empty());

        assert!(store
            .move_workflow_step_leaving(
                "run-1",
                "verify",
                &[StepStatus::Waiting],
                StepStatus::Succeeded,
                Some(r#"{"verdict":"failed"}"#),
                Some("The test failed."),
                None,
                false,
                &[note],
            )
            .unwrap());
        let moved = store.workflow_steps("run-1").unwrap();
        assert_eq!(moved[0].status, "succeeded");
        let saved = store.workflow_artifacts("run-1").unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name, "failure-verify");
        assert_eq!(saved[0].body, "login broke");
    }

    #[test]
    fn a_terminal_needs_the_code_and_five_wrong_ones_lock_it() {
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        assert_eq!(
            store
                .record_workflow_approval(
                    "run-1",
                    "sign-off",
                    "approved",
                    None,
                    "ada",
                    Some("nope")
                )
                .unwrap(),
            ApprovalWrite::NoCode
        );
        let code = store
            .begin_approval_code("run-1", "sign-off")
            .unwrap()
            .unwrap();
        assert!(store
            .workflow_approval("run-1", "sign-off")
            .unwrap()
            .is_none());
        let hash: Vec<u8> = store
            .conn()
            .query_row(
                "SELECT code_hash FROM workflow_approval_decisions
                 WHERE run_id = 'run-1' AND step_id = 'sign-off'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!String::from_utf8_lossy(&hash).contains(&code));
        for n in 1..crate::workflow::code::ATTEMPT_LIMIT {
            assert_eq!(
                store
                    .record_workflow_approval(
                        "run-1",
                        "sign-off",
                        "approved",
                        None,
                        "ada",
                        Some("WRONG123"),
                    )
                    .unwrap(),
                ApprovalWrite::WrongCode,
                "attempt {n}"
            );
        }
        assert_eq!(
            store
                .record_workflow_approval(
                    "run-1",
                    "sign-off",
                    "approved",
                    None,
                    "ada",
                    Some("WRONG123"),
                )
                .unwrap(),
            ApprovalWrite::CodeLocked
        );
        assert_eq!(
            store
                .record_workflow_approval("run-1", "sign-off", "approved", None, "ada", Some(&code))
                .unwrap(),
            ApprovalWrite::CodeLocked
        );
        assert!(store.approval_code_locked("run-1", "sign-off").unwrap());
        let fresh = store
            .begin_approval_code("run-1", "sign-off")
            .unwrap()
            .unwrap();
        assert!(!store.approval_code_locked("run-1", "sign-off").unwrap());
        assert_eq!(
            store
                .record_workflow_approval(
                    "run-1",
                    "sign-off",
                    "approved",
                    None,
                    "ada",
                    Some(&fresh),
                )
                .unwrap(),
            ApprovalWrite::Recorded
        );
        assert_eq!(
            store
                .workflow_approval("run-1", "sign-off")
                .unwrap()
                .unwrap()
                .decision,
            "approved"
        );
    }

    #[test]
    fn a_code_replaced_while_it_is_checked_is_not_accepted() {
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        let code = store
            .begin_approval_code("run-1", "sign-off")
            .unwrap()
            .unwrap();
        let original: Vec<u8> = store
            .conn()
            .query_row(
                "SELECT code_hash FROM workflow_approval_decisions
                 WHERE run_id = 'run-1' AND step_id = 'sign-off'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        // The hook runs after the presented code has matched and before the write,
        // which is the window a restart reissue has while the hash runs. The pointer
        // stays valid: the hook runs before this function returns, and is then cleared.
        let store_ptr: *const Store = &store;
        CODE_CHECK_HOOK.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                let store = unsafe { &*store_ptr };
                // A different hash, attempts left as they are. This is what a restart
                // reissue stores. No need to hash a real code to prove the write refuses it.
                store
                    .save_approval_code(
                        "run-1",
                        "sign-off",
                        "REPLACED",
                        b"other-salt",
                        &[9u8; 32],
                        false,
                    )
                    .unwrap();
            }));
        });
        let result = store.record_workflow_approval(
            "run-1",
            "sign-off",
            "approved",
            None,
            "ada",
            Some(&code),
        );
        CODE_CHECK_HOOK.with(|hook| *hook.borrow_mut() = None);
        assert_eq!(result.unwrap(), ApprovalWrite::WrongCode);
        assert!(store
            .workflow_approval("run-1", "sign-off")
            .unwrap()
            .is_none());
        let now: Vec<u8> = store
            .conn()
            .query_row(
                "SELECT code_hash FROM workflow_approval_decisions
                 WHERE run_id = 'run-1' AND step_id = 'sign-off'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_ne!(now, original);
        let attempts: i64 = store
            .conn()
            .query_row(
                "SELECT attempts FROM workflow_approval_decisions WHERE run_id = 'run-1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(attempts, 0);
    }

    #[test]
    fn an_answer_code_replaced_while_it_is_checked_is_not_accepted() {
        use crate::workflow::waits::AnswerWrite;
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        store
            .conn()
            .execute(
                "INSERT INTO workflow_step_runs
                 (run_id, step_id, position, action, status)
                 VALUES ('run-1', 'ask', 1, 'wait_session', 'waiting')",
                [],
            )
            .unwrap();
        store
            .open_workflow_wait(
                "run-1",
                "ask",
                crate::workflow::waits::KIND_QUESTION,
                crate::workflow::waits::BLOCKED_QUESTION,
                crate::workflow::waits::ACTION_QUESTION,
                Some("Which name?"),
                "[]",
                "{}",
            )
            .unwrap();
        let code = store.begin_answer_code("run-1", "ask").unwrap().unwrap();
        let original: Vec<u8> = store
            .conn()
            .query_row(
                "SELECT code_hash FROM workflow_waits
                 WHERE run_id = 'run-1' AND step_id = 'ask'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        // The hook runs after the presented code has matched and before the write,
        // which is the window a restart reissue has while the hash runs.
        let store_ptr: *const Store = &store;
        CODE_CHECK_HOOK.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                let store = unsafe { &*store_ptr };
                store
                    .save_answer_code("run-1", "ask", "REPLACED", b"other-salt", &[9u8; 32], false)
                    .unwrap();
            }));
        });
        let result =
            crate::workflow::waits::answer_with_code(&store, "run-1", "ask", "Ship", "ada", &code);
        CODE_CHECK_HOOK.with(|hook| *hook.borrow_mut() = None);
        assert_eq!(result.unwrap(), AnswerWrite::WrongCode);
        assert!(store
            .workflow_wait("run-1", "ask")
            .unwrap()
            .unwrap()
            .answer
            .is_none());
        let now: Vec<u8> = store
            .conn()
            .query_row(
                "SELECT code_hash FROM workflow_waits
                 WHERE run_id = 'run-1' AND step_id = 'ask'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_ne!(now, original);
        let attempts: i64 = store
            .conn()
            .query_row(
                "SELECT attempts FROM workflow_waits WHERE run_id = 'run-1' AND step_id = 'ask'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(attempts, 0);
    }

    #[test]
    fn the_app_decides_without_a_code() {
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        assert_eq!(
            store
                .record_workflow_approval("run-1", "sign-off", "rejected", Some("no"), "app", None)
                .unwrap(),
            ApprovalWrite::Recorded
        );
    }

    #[test]
    fn a_recorded_decision_blocks_the_timeout_and_a_timeout_refuses_a_late_one() {
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        store
            .record_workflow_approval("run-1", "sign-off", "approved", None, "ada", None)
            .unwrap();
        let moved = store
            .move_workflow_step_unless_decided(
                "run-1",
                "sign-off",
                &[StepStatus::Waiting],
                StepStatus::Failed,
                None,
                Some("Timed out after 1s."),
                None,
                false,
            )
            .unwrap();
        assert!(!moved);
        assert_eq!(store.workflow_steps("run-1").unwrap()[0].status, "waiting");

        waiting_approval(&store, "run-2");
        assert!(store
            .move_workflow_step(
                "run-2",
                "sign-off",
                &[StepStatus::Waiting],
                StepStatus::Failed,
                None,
                Some("Timed out after 1s."),
                None,
                false,
            )
            .unwrap());
        assert!(matches!(
            store
                .record_workflow_approval("run-2", "sign-off", "approved", None, "ada", None)
                .unwrap(),
            ApprovalWrite::NotWaiting
        ));
    }

    #[test]
    fn a_second_record_replaces_the_step_artifacts() {
        let store = Store::in_memory();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_runs
                 (id, workflow_id, workflow_name, definition, workspace_name, inputs, status,
                  requested_by, created_at)
                 VALUES ('run-1', 'demo', 'Demo', 'id: demo\n', 'fix', '{}', 'running', 'cli', 1)",
                [],
            )
            .unwrap();
        let spec = |body: &str| NewWorkflowArtifact {
            name: "spec".into(),
            source: "file".into(),
            detail: Some("SPEC.md".into()),
            body: body.into(),
            truncated: false,
        };
        let notes = NewWorkflowArtifact {
            name: "notes".into(),
            source: "text".into(),
            detail: None,
            body: "first notes".into(),
            truncated: false,
        };
        store
            .replace_step_artifacts("run-1", "draft", &[spec("v1"), notes])
            .unwrap();
        let mut again = spec("v2");
        again.truncated = true;
        store
            .replace_step_artifacts("run-1", "draft", &[again])
            .unwrap();
        let rows = store.workflow_artifacts("run-1").unwrap();
        assert_eq!(rows.len(), 1, "the step's previous names are gone");
        assert_eq!(rows[0].body, "v2");
        assert!(rows[0].truncated);
        assert_eq!(rows[0].step_id, "draft");
    }

    #[test]
    fn artifacts_and_the_success_are_one_change() {
        let store = Store::in_memory();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_runs
                 (id, workflow_id, workflow_name, definition, workspace_name, inputs, status,
                  requested_by, created_at)
                 VALUES ('run-1', 'demo', 'Demo', 'id: demo\n', 'fix', '{}', 'running', 'cli', 1)",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "INSERT INTO workflow_step_runs (run_id, step_id, position, action, status)
                 VALUES ('run-1', 'draft', 0, 'notify', 'running')",
                [],
            )
            .unwrap();
        let spec = |body: &str| NewWorkflowArtifact {
            name: "spec".into(),
            source: "text".into(),
            detail: None,
            body: body.into(),
            truncated: false,
        };
        assert!(store
            .finish_step_with_artifacts(
                "run-1",
                "draft",
                &[StepStatus::Running],
                StepStatus::Succeeded,
                &[spec("v1")],
                Some(r#"{"outcome":"settled"}"#),
                Some("done"),
                None,
                false,
            )
            .unwrap());
        assert_eq!(
            store.workflow_steps("run-1").unwrap()[0].status,
            "succeeded"
        );
        assert_eq!(store.workflow_artifacts("run-1").unwrap()[0].body, "v1");

        store
            .conn()
            .execute(
                "UPDATE workflow_runs SET status = 'cancelled' WHERE id = 'run-1'",
                [],
            )
            .unwrap();
        store
            .conn()
            .execute(
                "UPDATE workflow_step_runs SET status = 'running' WHERE run_id = 'run-1'",
                [],
            )
            .unwrap();
        assert!(!store
            .finish_step_with_artifacts(
                "run-1",
                "draft",
                &[StepStatus::Running],
                StepStatus::Succeeded,
                &[spec("v2")],
                Some("{}"),
                None,
                None,
                false,
            )
            .unwrap());
        assert_eq!(
            store.workflow_artifacts("run-1").unwrap()[0].body,
            "v1",
            "a stopped run keeps the previous body"
        );
        assert_eq!(store.workflow_steps("run-1").unwrap()[0].status, "running");
    }

    #[test]
    fn data_survives_reopening_and_migrations_run_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("yardsort.db");
        Store::open(&path)
            .unwrap()
            .add_project("app", "/code/app")
            .unwrap();
        let reopened = Store::open(&path).unwrap();
        assert_eq!(names(&reopened), ["app"]);
    }

    #[test]
    fn a_database_from_the_future_is_refused_not_mangled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        drop(Store::open(&path).unwrap());
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 999)
            .unwrap();
        assert!(matches!(
            Store::open(&path),
            Err(StoreError::TooNew { found: 999, .. })
        ));
    }

    /// Going back to an older version needs the database as it was before the newer one
    /// upgraded it. On 2026-09-29 there was none, and the only way back was forward.
    #[test]
    fn an_upgrade_keeps_a_copy_the_version_before_it_can_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            conn.execute(
                "INSERT INTO projects VALUES ('p', 'app', '/code/app', 0, 0)",
                [],
            )
            .unwrap();
        }
        assert_eq!(readable_copy_before_upgrade(&path), None);

        let store = Store::open(&path).unwrap();
        store.add_project("after", "/code/after").unwrap();

        let copy = readable_copy_before_upgrade(&path).expect("a copy from before the upgrade");
        assert_eq!(copy, dir.path().join("yardsort.db.before-upgrade"));
        let old = Connection::open(&copy).unwrap();
        let schema: u32 = old
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(schema, 1, "the version before the upgrade can open it");
        let names: Vec<String> = old
            .prepare("SELECT name FROM projects")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            names,
            ["app"],
            "as it was before the upgrade, and nothing since"
        );
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.contains("partial"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    /// An upgrade over several migrations that stopped partway, then was tried again. It used to
    /// commit each migration on its own, so the database was left between the two schemas; the
    /// retry then copied that, over the only copy the version before could open.
    #[test]
    fn an_interrupted_upgrade_keeps_the_copy_of_where_it_started() {
        let schema = |path: &Path| -> u32 {
            Connection::open(path)
                .unwrap()
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap()
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        let copy = copy_before_upgrade(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE first (x)").unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
        }

        // The third migration fails, after the second would have committed on its own.
        let broken = [
            "CREATE TABLE first (x)",
            "CREATE TABLE second (x)",
            "NOT SQL",
        ];
        let mut conn = Connection::open(&path).unwrap();
        assert!(upgrade(&mut conn, &broken, Some(&path)).is_err());
        drop(conn);
        assert_eq!(schema(&path), 1, "nothing of the upgrade is left");
        assert_eq!(schema(&copy), 1);

        let fixed = [
            "CREATE TABLE first (x)",
            "CREATE TABLE second (x)",
            "CREATE TABLE third (x)",
        ];
        let mut conn = Connection::open(&path).unwrap();
        upgrade(&mut conn, &fixed, Some(&path)).unwrap();
        drop(conn);
        assert_eq!(schema(&path), 3);
        assert_eq!(
            schema(&copy),
            1,
            "still the schema the version before can open"
        );
    }

    #[test]
    fn a_new_or_current_database_needs_no_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        drop(Store::open(&path).unwrap());
        drop(Store::open(&path).unwrap());
        assert!(!copy_before_upgrade(&path).exists());
    }

    /// The CLI and the app are two processes on one database. Two `Store`s writing at once must
    /// both get their rows in — which is what [`BUSY_TIMEOUT`] buys: without it the second
    /// writer is told `SQLITE_BUSY` straight away instead of waiting for the first to finish.
    #[test]
    fn two_stores_on_one_file_can_both_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("yardsort.db");
        let (app, cli) = (Store::open(&path).unwrap(), Store::open(&path).unwrap());

        const EACH: usize = 25;
        std::thread::scope(|scope| {
            for (store, whose) in [(&app, "app"), (&cli, "cli")] {
                scope.spawn(move || {
                    for n in 0..EACH {
                        store
                            .add_project(&format!("{whose}-{n}"), &format!("/code/{whose}/{n}"))
                            .unwrap_or_else(|e| panic!("{whose} could not write row {n}: {e}"));
                    }
                });
            }
        });

        assert_eq!(app.projects().unwrap().len(), EACH * 2);
    }

    #[test]
    fn a_project_shares_its_agents_conversations_until_turned_off() {
        let store = Store::in_memory();
        let project = store.add_project("app", "/code/app").unwrap();
        assert!(
            store.conversations_shared(&project.id).unwrap(),
            "on by default"
        );
        store.set_conversations_shared(&project.id, false).unwrap();
        assert!(!store.conversations_shared(&project.id).unwrap());
        store.set_conversations_shared(&project.id, true).unwrap();
        assert!(store.conversations_shared(&project.id).unwrap());
    }

    #[test]
    fn a_window_and_a_phone_cannot_both_decide() {
        use std::sync::{Arc, Barrier};
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        let code = store
            .begin_approval_code("run-1", "sign-off")
            .unwrap()
            .unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let phone_barrier = Arc::clone(&barrier);
        // The pointer is shared with the phone thread for this scope only. The hook and
        // the write both finish before the scope ends, so the store is still alive.
        struct Share(*const Store);
        impl Share {
            fn get(&self) -> &Store {
                // SAFETY: the caller keeps this pointer inside the thread scope that
                // borrowed `store`, and does not use it after that scope ends.
                unsafe { &*self.0 }
            }
        }
        // SAFETY: the pointer is used only inside this thread scope, and every use
        // finishes before `store` is dropped.
        unsafe impl Send for Share {}
        let share = Share(&raw const store);
        let code_phone = code.clone();
        let (window, phone) = std::thread::scope(|scope| {
            let phone = scope.spawn(move || {
                CODE_CHECK_HOOK.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        phone_barrier.wait();
                    }));
                });
                let store = share.get();
                let stamp = PhoneStamp {
                    key: "decision-1".into(),
                    device_id: "phone-1".into(),
                    fingerprint: "same".into(),
                    attempt: 0,
                    round: 0,
                };
                let result = store.record_phone_approval(
                    "run-1",
                    "sign-off",
                    "approved",
                    None,
                    "phone",
                    &code_phone,
                    &stamp,
                );
                CODE_CHECK_HOOK.with(|hook| *hook.borrow_mut() = None);
                result.unwrap()
            });
            let window = scope.spawn(|| {
                barrier.wait();
                store
                    .record_workflow_approval("run-1", "sign-off", "approved", None, "ada", None)
                    .unwrap()
            });
            (window.join().unwrap(), phone.join().unwrap())
        });
        let recorded = [&window, &phone]
            .into_iter()
            .filter(|result| **result == ApprovalWrite::Recorded)
            .count();
        assert_eq!(recorded, 1, "window {window:?} phone {phone:?}");
        assert_eq!(
            store
                .workflow_approval("run-1", "sign-off")
                .unwrap()
                .unwrap()
                .decision,
            "approved"
        );
    }

    #[test]
    fn a_window_and_a_phone_cannot_both_answer() {
        use crate::workflow::waits::AnswerWrite;
        use std::sync::{Arc, Barrier};
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        store
            .conn()
            .execute(
                "INSERT INTO workflow_step_runs
                 (run_id, step_id, position, action, status)
                 VALUES ('run-1', 'ask', 1, 'wait_session', 'waiting')",
                [],
            )
            .unwrap();
        store
            .open_workflow_wait(
                "run-1",
                "ask",
                "question",
                "your answer",
                "Answer the question.",
                Some("Which name?"),
                "[]",
                "{}",
            )
            .unwrap();
        let code = store.begin_answer_code("run-1", "ask").unwrap().unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let phone_barrier = Arc::clone(&barrier);
        struct Share(*const Store);
        impl Share {
            fn get(&self) -> &Store {
                // SAFETY: the caller keeps this pointer inside the thread scope that
                // borrowed `store`, and does not use it after that scope ends.
                unsafe { &*self.0 }
            }
        }
        // SAFETY: the pointer is used only inside this thread scope, and every use
        // finishes before `store` is dropped.
        unsafe impl Send for Share {}
        let share = Share(&raw const store);
        let code_phone = code.clone();
        let (window, phone) = std::thread::scope(|scope| {
            let phone = scope.spawn(move || {
                CODE_CHECK_HOOK.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        phone_barrier.wait();
                    }));
                });
                let store = share.get();
                let stamp = PhoneStamp {
                    key: "decision-ask".into(),
                    device_id: "phone-1".into(),
                    fingerprint: "answer".into(),
                    attempt: 0,
                    round: 0,
                };
                let result =
                    store.answer_phone_wait("run-1", "ask", "Ship", "phone", &code_phone, &stamp);
                CODE_CHECK_HOOK.with(|hook| *hook.borrow_mut() = None);
                result.unwrap()
            });
            let window = scope.spawn(|| {
                barrier.wait();
                store
                    .answer_workflow_wait("run-1", "ask", "Hold", "ada", None)
                    .unwrap()
            });
            (window.join().unwrap(), phone.join().unwrap())
        });
        let recorded = [&window, &phone]
            .into_iter()
            .filter(|result| **result == AnswerWrite::Recorded)
            .count();
        assert_eq!(recorded, 1, "window {window:?} phone {phone:?}");
    }

    #[test]
    fn a_phone_retry_applies_once_and_a_different_body_conflicts() {
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        let code = store
            .begin_approval_code("run-1", "sign-off")
            .unwrap()
            .unwrap();
        let stamp = PhoneStamp {
            key: "decision-1".into(),
            device_id: "phone-1".into(),
            fingerprint: "approve".into(),
            attempt: 0,
            round: 0,
        };
        assert_eq!(
            store
                .record_phone_approval(
                    "run-1", "sign-off", "approved", None, "phone", &code, &stamp,
                )
                .unwrap(),
            ApprovalWrite::Recorded
        );
        assert_eq!(
            store
                .record_phone_approval(
                    "run-1", "sign-off", "approved", None, "phone", "WRONG123", &stamp,
                )
                .unwrap(),
            ApprovalWrite::Recorded
        );
        let other = PhoneStamp {
            fingerprint: "reject".into(),
            ..stamp.clone()
        };
        assert_eq!(
            store
                .record_phone_approval(
                    "run-1", "sign-off", "rejected", None, "phone", &code, &other,
                )
                .unwrap(),
            ApprovalWrite::Conflict
        );
        let again = PhoneStamp {
            key: "decision-2".into(),
            ..stamp
        };
        assert_eq!(
            store
                .record_phone_approval(
                    "run-1",
                    "sign-off",
                    "rejected",
                    Some("no"),
                    "phone",
                    &code,
                    &again,
                )
                .unwrap(),
            ApprovalWrite::AlreadyDecided
        );
    }

    #[test]
    fn a_phone_decision_after_rewind_cancel_or_a_new_code_does_not_apply() {
        let store = Store::in_memory();
        waiting_approval(&store, "run-1");
        let code = store
            .begin_approval_code("run-1", "sign-off")
            .unwrap()
            .unwrap();
        let stamp = PhoneStamp {
            key: "decision-1".into(),
            device_id: "phone-1".into(),
            fingerprint: "approve".into(),
            attempt: 0,
            round: 0,
        };
        assert_eq!(
            store
                .record_phone_approval(
                    "run-1", "sign-off", "approved", None, "phone", &code, &stamp,
                )
                .unwrap(),
            ApprovalWrite::Recorded
        );
        let device: String = store
            .conn()
            .query_row(
                "SELECT device_id FROM workflow_approval_decisions
                 WHERE run_id = 'run-1' AND step_id = 'sign-off'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(device, "phone-1");
        assert!(store
            .rewind_workflow(
                "run-1",
                "sign-off",
                &[StepStatus::Waiting],
                0,
                &["sign-off".to_owned()],
                &[],
            )
            .unwrap());
        let archived: String = store
            .conn()
            .query_row(
                "SELECT device_id FROM workflow_approval_history
                 WHERE run_id = 'run-1' AND step_id = 'sign-off'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(archived, "phone-1");
        store
            .conn()
            .execute(
                "UPDATE workflow_step_runs SET status = 'waiting'
                 WHERE run_id = 'run-1' AND step_id = 'sign-off'",
                [],
            )
            .unwrap();
        let fresh = store
            .begin_approval_code("run-1", "sign-off")
            .unwrap()
            .unwrap();
        assert_ne!(fresh, code);
        assert_eq!(
            store
                .record_phone_approval(
                    "run-1", "sign-off", "approved", None, "phone", &code, &stamp,
                )
                .unwrap(),
            ApprovalWrite::Recorded
        );
        assert!(store
            .workflow_approval("run-1", "sign-off")
            .unwrap()
            .is_none());
        let second = PhoneStamp {
            key: "decision-2".into(),
            ..stamp.clone()
        };
        assert_eq!(
            store
                .record_phone_approval(
                    "run-1", "sign-off", "approved", None, "phone", &code, &second,
                )
                .unwrap(),
            ApprovalWrite::WrongCode
        );
        assert_eq!(
            store
                .record_phone_approval(
                    "run-1", "sign-off", "approved", None, "phone", &code, &second,
                )
                .unwrap(),
            ApprovalWrite::WrongCode
        );
        let attempts: i64 = store
            .conn()
            .query_row(
                "SELECT attempts FROM workflow_approval_decisions WHERE run_id = 'run-1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(attempts, 1);
        assert_eq!(
            store
                .record_phone_approval(
                    "run-1",
                    "sign-off",
                    "approved",
                    None,
                    "phone",
                    &fresh,
                    &PhoneStamp {
                        key: "decision-3".into(),
                        ..stamp
                    },
                )
                .unwrap(),
            ApprovalWrite::Recorded
        );
        store.cancel_workflow_run("run-2", "stopped").ok();
        waiting_approval(&store, "run-2");
        let code = store
            .begin_approval_code("run-2", "sign-off")
            .unwrap()
            .unwrap();
        store.cancel_workflow_run("run-2", "stopped").unwrap();
        assert!(matches!(
            store
                .record_phone_approval(
                    "run-2",
                    "sign-off",
                    "approved",
                    None,
                    "phone",
                    &code,
                    &PhoneStamp {
                        key: "decision-4".into(),
                        device_id: "phone-1".into(),
                        fingerprint: "approve".into(),
                        attempt: 0,
                        round: 0,
                    },
                )
                .unwrap(),
            ApprovalWrite::RunEnded { .. }
        ));
    }
}
