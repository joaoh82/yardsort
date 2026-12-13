//! The host's side of the remote protocol: an allowlisted facade over the store, git and the
//! terminal daemon.
//!
//! What a phone or another computer may ask is [`remote_proto::Operation`]; this module answers
//! it for one host. It is a translation layer, not a passage: each answer is built field by field
//! from what the app already shows, and the types it builds into ([`remote_proto::model`]) have
//! no room for a path, an argument list, an environment, a label or a byte of terminal output.
//!
//! **There is no listener here, and none may be added in front of this.** Every call takes a
//! [`Grant`], and the only one that may be passed is what [`host::grant_for`] returns: a device
//! this host's person approved here, whose grant the server still has in force. Requests reach a
//! host through the server's relay, which the host connects out to, never through a port of its
//! own: [`serve`] answers one device's channel on that link.
//!
//! What is checked, in order, for every request:
//!
//! 1. The protocol major. Another one is `protocol_incompatible`.
//! 2. The request's own bounds.
//! 3. The grant's scope for the operation. Missing is `forbidden`.
//! 4. The project the request reaches, against the grant's projects. Outside it is `not_found`,
//!    exactly like an id that does not exist, so ids cannot be probed.
//!
//! Activity is read only from the `metadata` privacy class, and only through an allowlist of
//! fields, each checked again on the way out: see [`activity`].
//!
//! Every response fits in [`remote_proto::MAX_CONTROL_FRAME`]. Text is [`clip`]ped to the
//! protocol's limits as it is copied, which bounds one item of any list, and a page holds as
//! many items as fit, never more than asked: see [`fitting`].
//!
//! The terminal operations need state that outlives one request — the streams a device watches
//! and the leases it holds — so [`serve::Visitor`] answers them, after this facade's checks
//! ([`HostFacade::check`]) and with its rules for which terminals a grant reaches
//! ([`HostFacade::reachable_terminal`]). The facade on its own still answers them `unsupported`,
//! and advertises them only when it is `interactive`. It never writes to a terminal, resizes one
//! or attaches to one itself. Following activity (`activity.subscribe`) is the same: the visitor
//! keeps each subscription's position, and asks the facade where one starts
//! ([`HostFacade::subscription_start`]) and what came after it ([`HostFacade::recorded_after`]),
//! under the same rules as `activity.list`.
//!
//! Nothing here writes to the store either, with one exception. Starting an agent, which does, is
//! answered by the visitor with what the app lends it ([`start::Starting`]), and only to a grant
//! that may type into a terminal: it is no more than that grant could do in a shell. The
//! exception is the same power: letting a waiting smoke test run, or refusing it ([`smoke`]),
//! which records the person's answer as the window's approval card does. There is no route to
//! approve, edit or propose memory: an agent can reach a terminal, and a terminal could one day reach a remote
//! client, so the only way to approve memory stays the desktop's Memory view.

use pty_host::{SessionInfo, SessionState, TerminalHost};
use remote_proto::{
    clip, page_size, ActivityEvent, ActivityListParams, ActivityPage, ActivitySubscribeParams,
    BranchRef, Cursor, ErrorCode, Grant, Hello, HostDescription, HostId, MemoryId,
    MemoryListParams, MemoryNote, MemoryPage, Operation, Outcome, Platform, ProcessState,
    ProjectId, ProjectSummary, ProtocolVersion, RemoteError, Reply, Request, Response,
    SessionListParams, SessionPage, SessionRecordId, SessionSummary, TaskLink, TermSize,
    TerminalActivity, TerminalId, TerminalPurpose, TerminalSummary, TerminalsLater,
    TerminalsLaterReason, Welcome, WorkspaceDetail, WorkspaceId, WorkspaceKind,
    WorkspaceListParams, WorkspacePage, WorkspaceSummary, WorkspaceTerminal, MAX_LABEL, MAX_LINK,
    MAX_NOTE, MAX_PAGE, MAX_TASKS, MAX_TERMINALS, MAX_TEXT, PROTOCOL_MAJOR,
};
use serde::Serialize;

use crate::git::Git;
use crate::launch::{HARNESS_LABEL, PROJECT_RUN_LABEL, RECORD_LABEL, RUN_LABEL, WORKSPACE_LABEL};
use crate::projects::{self, Projects};
use crate::store::{EventBound, EventFilter, ProjectRow, SessionRow, Store, WorkspaceRow};
use crate::tasks::delegate::TaskRef;

pub use conversation::Conversations;
pub use pull::PullRequests;
pub use smoke::TestGate;

/// The operations this host answers. Advertised in [`HostDescription::capabilities`]; anything
/// else is `unsupported`.
pub const ANSWERED: &[&str] = &[
    "host.describe",
    "workspace.list",
    "workspace.describe",
    "session.list",
    "activity.list",
    "memory.list",
];

/// The terminal operations, answered by [`serve::Visitor`] and advertised when the facade is
/// `interactive`.
pub const TERMINAL_OPERATIONS: &[&str] = &[
    "terminal.attach",
    "terminal.detach",
    "terminal.acquire",
    "terminal.renew",
    "terminal.release",
    "terminal.input",
    "terminal.resize",
];

/// Following activity, answered by [`serve::Visitor`] and advertised when the facade serves a
/// device's channel.
pub const SUBSCRIPTION_OPERATIONS: &[&str] = &["activity.subscribe", "activity.unsubscribe"];

/// Workflow runs, answered when the desktop is driving them.
pub const WORKFLOW_OPERATIONS: &[&str] = &[
    "workflow.run.list",
    "workflow.run.get",
    "workflow.challenge",
    "workflow.decide",
];

/// Starting agents and uploading files, answered by [`serve::Visitor`] and advertised when the
/// facade serves a device's channel with something to start them ([`start::Starting`]).
pub const START_OPERATIONS: &[&str] = &[
    "harness.list",
    "workspace.start",
    "session.start",
    "upload.begin",
    "upload.chunk",
    "session.resume",
    "project.branches",
    "project.clone",
    "shell.start",
    "workspace.rename",
    "workspace.archive",
    "workspace.delete",
    "workspace.changes",
    "workspace.files",
    "file.read",
    "workspace.publish",
    "workspace.commit",
    "workspace.push",
    "pull_request.open",
    "pull_request.merge",
    "harness.models",
];

/// Reading conversations and answering their agents' questions, answered when the facade knows
/// where agents keep them ([`Conversations`]).
pub const CONVERSATION_OPERATIONS: &[&str] = &["conversation.read", "approval.answer"];

/// Smoke test runs waiting for their person, answered when the host carries runs out
/// ([`TestGate`]).
pub const TEST_OPERATIONS: &[&str] = &["test.waiting", "test.decide"];

/// Pull requests as the host last read them, answered when the host reads them
/// ([`PullRequests`]).
pub const PULL_OPERATIONS: &[&str] = &["pull.list", "pull.describe"];

/// The Notifications list, answered when whatever runs this host's terminals keeps it
/// ([`crate::notifications::Keeper`]).
pub const NOTIFICATION_OPERATIONS: &[&str] = &["notification.list", "notification.seen"];

/// Being told when the list changes, answered by [`serve::Visitor`] and advertised when the
/// facade serves a device's channel and the list is kept.
pub const NOTIFICATION_FOLLOW_OPERATIONS: &[&str] =
    &["notification.follow", "notification.unfollow"];

/// Who this host is, to remote clients. Supplied by whoever builds the facade: no host identity
/// is stored before Remote is enabled, so nothing is created for people who never use it.
#[derive(Debug, Clone)]
pub struct HostIdentity {
    pub id: HostId,
    pub name: String,
}

pub struct HostFacade<'a> {
    pub store: &'a Store,
    pub git: &'a Git,
    /// The terminal daemon, when one answers. Without it, a session's record is all there is to
    /// go on, and its process state is reported as unknown rather than guessed.
    pub terminals: Option<&'a dyn TerminalHost>,
    pub host: &'a HostIdentity,
    /// The terminal operations are answered, by [`serve::Visitor`]: the facade is serving a
    /// device's channel, and the daemon shares control.
    pub interactive: bool,
    /// Activity subscriptions are answered, by [`serve::Visitor`]: the facade is serving a
    /// device's channel.
    pub subscriptions: bool,
    /// Starting agents and uploading files are answered, by [`serve::Visitor`], with this. It
    /// also says which conversations could be resumed.
    pub starting: Option<&'a dyn start::Starting>,
    /// Why the terminal operations are not answered, when a device should hear it: they would
    /// be, but for something that passes. Said in `host.describe`, and as their refusal.
    pub terminals_later: Option<TerminalsLater>,
    /// Workflow runs are answered. The desktop sets this. A headless host does not drive
    /// workflows, so it leaves this false and the operations are unsupported.
    pub workflow: bool,
    /// Where agents keep their conversations and open questions. Without it, `conversation.read`
    /// and `approval.answer` are unsupported.
    pub conversations: Option<&'a Conversations>,
    /// What is told once a device decided a waiting smoke test run. Without it — a headless
    /// host, which queues no runs — `test.waiting` and `test.decide` are unsupported.
    pub tests: Option<&'a dyn TestGate>,
    /// What the host last read of its projects' pull requests. Without it `pull.list` and
    /// `pull.describe` are unsupported.
    pub pulls: Option<&'a dyn PullRequests>,
    /// What keeps this host's Notifications list. Without it the `notification.*` operations
    /// are unsupported.
    pub notifications: Option<&'a crate::notifications::Keeper>,
}

/// What a device is told of terminals in a daemon from before leases, which the app keeps for the
/// programs running in it and replaces when it next starts with none (`daemon::Verdict`).
pub fn earlier_daemon() -> TerminalsLater {
    TerminalsLater {
        reason: TerminalsLaterReason::EarlierDaemon,
        message:
            "Every terminal on this computer, new ones too, runs in a background process from an \
                  earlier version of Yardsort, which cannot share them. Settings → Remote on the \
                  computer can replace it."
                .into(),
    }
}

type Answer<T> = Result<T, RemoteError>;

impl HostFacade<'_> {
    /// Answer a client's greeting, or say why this host cannot serve it.
    pub fn welcome(&self, hello: &Hello) -> Answer<Welcome> {
        Ok(Welcome {
            protocol: remote_proto::negotiate(hello)?,
            host: self.describe(),
        })
    }

    /// Answer one request read from untrusted bytes, as bytes to send back.
    pub fn handle_bytes(&self, grant: &Grant, bytes: &[u8]) -> Vec<u8> {
        let response = match remote_proto::decode_request(bytes) {
            Ok(request) => self.handle(grant, &request),
            Err(refusal) => *refusal,
        };
        remote_proto::encode_response(&response)
    }

    pub fn handle(&self, grant: &Grant, request: &Request) -> Response {
        Response {
            request_id: Some(request.request_id.clone()),
            outcome: match self.answer(grant, request) {
                Ok(reply) => Outcome::Result(reply),
                Err(error) => Outcome::Error(error),
            },
        }
    }

    /// What every request must pass, whatever it asks: steps 1 to 3 above.
    pub fn check(&self, grant: &Grant, request: &Request) -> Answer<()> {
        if request.protocol.major != PROTOCOL_MAJOR {
            return Err(RemoteError::incompatible());
        }
        let operation = &request.operation;
        operation.validate()?;
        if let Some(scope) = operation.scope() {
            if !grant.allows(scope) {
                return Err(RemoteError::forbidden(scope));
            }
        }
        Ok(())
    }

    /// A terminal of a workspace the grant reaches. Any other terminal — one in another
    /// project, one that belongs to no workspace, one that does not exist — is `not_found`.
    pub fn reachable_terminal(&self, grant: &Grant, id: &TerminalId) -> Answer<SessionInfo> {
        let info = self
            .terminals
            .ok_or_else(RemoteError::not_found)?
            .info(&pty_host::SessionId(id.as_str().to_owned()))
            .map_err(|_| RemoteError::not_found())?;
        let workspace = info
            .labels
            .get(WORKSPACE_LABEL)
            .ok_or_else(RemoteError::not_found)?;
        self.reachable_workspace(grant, &local_id(workspace)?)?;
        Ok(info)
    }

    fn answer(&self, grant: &Grant, request: &Request) -> Answer<Reply> {
        self.check(grant, request)?;
        let operation = &request.operation;
        match operation {
            Operation::HostDescribe => Ok(Reply::Host(self.describe())),
            Operation::WorkspaceList(params) => {
                self.workspaces(grant, params).map(Reply::Workspaces)
            }
            Operation::WorkspaceDescribe(params) => self
                .workspace(grant, &params.workspace)
                .map(Reply::Workspace),
            Operation::SessionList(params) => self.sessions(grant, params).map(Reply::Sessions),
            Operation::ActivityList(params) => self.activity(grant, params).map(Reply::Activity),
            Operation::MemoryList(params) => self.memory(grant, params).map(Reply::Memory),
            Operation::ConversationRead(params) => {
                self.conversation(grant, params).map(Reply::Conversation)
            }
            Operation::TestWaiting(params) => {
                self.tests_waiting(grant, params).map(Reply::TestsWaiting)
            }
            Operation::TestDecide(params) => self.decide_test(grant, params).map(|()| Reply::Done),
            Operation::PullList(params) => self.pulls(grant, params).map(Reply::Pulls),
            Operation::PullDescribe(params) => self
                .pull(grant, params)
                .map(|detail| Reply::Pull(Box::new(detail))),
            Operation::NotificationList(_) => {
                self.notification_list(grant).map(Reply::Notifications)
            }
            Operation::NotificationSeen(params) => {
                self.notifications_seen(grant, params).map(|()| Reply::Done)
            }
            Operation::NotificationFollow | Operation::NotificationUnfollow => {
                Err(RemoteError::new(
                    ErrorCode::Unsupported,
                    "Following the Notifications list is not available on this host yet.",
                ))
            }
            Operation::ApprovalAnswer(params) => {
                self.answer_ask(grant, params).map(|()| Reply::Done)
            }
            Operation::TerminalAttach(_)
            | Operation::TerminalDetach(_)
            | Operation::TerminalAcquire(_)
            | Operation::TerminalRenew(_)
            | Operation::TerminalRelease(_)
            | Operation::TerminalInput(_)
            | Operation::TerminalResize(_) => Err(RemoteError::new(
                ErrorCode::Unsupported,
                self.terminals_later.as_ref().map_or(
                    "Remote terminals are not available on this host yet.",
                    |later| later.message.as_str(),
                ),
            )),
            Operation::ActivitySubscribe(_) | Operation::ActivityUnsubscribe(_) => {
                Err(RemoteError::new(
                    ErrorCode::Unsupported,
                    "Following activity is not available on this host yet.",
                ))
            }
            Operation::WorkflowRunList(_)
            | Operation::WorkflowRunGet(_)
            | Operation::WorkflowChallenge(_)
            | Operation::WorkflowDecide(_) => Err(RemoteError::new(
                ErrorCode::Unsupported,
                "Workflows are not available from this computer yet.",
            )),
            Operation::HarnessList
            | Operation::WorkspaceStart(_)
            | Operation::SessionStart(_)
            | Operation::UploadBegin(_)
            | Operation::UploadChunk(_)
            | Operation::SessionResume(_)
            | Operation::ProjectBranches(_)
            | Operation::ProjectClone(_)
            | Operation::ShellStart(_)
            | Operation::WorkspaceRename(_)
            | Operation::WorkspaceArchive(_)
            | Operation::WorkspaceDelete(_)
            | Operation::WorkspaceChanges(_)
            | Operation::WorkspaceFiles(_)
            | Operation::FileRead(_)
            | Operation::WorkspacePublish(_)
            | Operation::WorkspaceCommit(_)
            | Operation::WorkspacePush(_)
            | Operation::PullRequestOpen(_)
            | Operation::PullRequestMerge(_)
            | Operation::HarnessModels(_) => Err(RemoteError::new(
                ErrorCode::Unsupported,
                self.terminals_later.as_ref().map_or(
                    "Starting agents from here is not available on this host yet.",
                    |later| later.message.as_str(),
                ),
            )),
        }
    }

    fn describe(&self) -> HostDescription {
        HostDescription {
            host: self.host.id.clone(),
            name: clip(&self.host.name, MAX_TEXT),
            platform: Platform::current(),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            protocol: ProtocolVersion::CURRENT,
            capabilities: ANSWERED
                .iter()
                .chain(if self.interactive {
                    TERMINAL_OPERATIONS
                } else {
                    &[]
                })
                .chain(if self.subscriptions {
                    SUBSCRIPTION_OPERATIONS
                } else {
                    &[]
                })
                .chain(if self.starting.is_some() {
                    START_OPERATIONS
                } else {
                    &[]
                })
                .chain(if self.workflow {
                    WORKFLOW_OPERATIONS
                } else {
                    &[]
                })
                .chain(if self.conversations.is_some() {
                    CONVERSATION_OPERATIONS
                } else {
                    &[]
                })
                .chain(if self.tests.is_some() {
                    TEST_OPERATIONS
                } else {
                    &[]
                })
                .chain(if self.pulls.is_some() {
                    PULL_OPERATIONS
                } else {
                    &[]
                })
                .chain(if self.notifications.is_some() {
                    NOTIFICATION_OPERATIONS
                } else {
                    &[]
                })
                .chain(if self.notifications.is_some() && self.subscriptions {
                    NOTIFICATION_FOLLOW_OPERATIONS
                } else {
                    &[]
                })
                .map(|&op| op.to_owned())
                .collect(),
            terminals_later: self.terminals_later.clone(),
        }
    }

    fn workspaces(&self, grant: &Grant, params: &WorkspaceListParams) -> Answer<WorkspacePage> {
        let projects = Projects {
            store: self.store,
            git: self.git,
        }
        .list()
        .map_err(|_| unreadable())?;

        let mut summaries = Vec::new();
        let mut shown = Vec::new();
        let mut wanted_found = params.project.is_none();
        for project in projects {
            let id = local_id::<ProjectId>(&project.id)?;
            if !grant.reaches(&id) {
                continue;
            }
            if let Some(wanted) = &params.project {
                if *wanted != id {
                    continue;
                }
                wanted_found = true;
            }
            shown.push(ProjectSummary {
                id: id.clone(),
                name: clip(&project.name, MAX_TEXT),
                missing: project.missing,
                remote: self.shareable_remote(&project.root_path),
            });
            for workspace in project.workspaces {
                if workspace.archived && !params.include_archived {
                    continue;
                }
                let running = self
                    .store
                    .sessions(&workspace.id)
                    .map_err(|_| unreadable())?
                    .iter()
                    .filter(|s| s.running)
                    .count();
                summaries.push(summary(&workspace, running)?);
            }
        }
        if !wanted_found {
            return Err(RemoteError::not_found());
        }

        // Only the projects a page needs, in the order they were listed.
        let grouping = |workspaces: &[WorkspaceSummary]| -> Vec<ProjectSummary> {
            shown
                .iter()
                .filter(|p| workspaces.iter().any(|w| w.project == p.id))
                .cloned()
                .collect()
        };
        let (workspaces, next) = page(
            summaries,
            |w| w.id.as_str(),
            params.cursor.as_ref(),
            params.limit,
            |workspaces| {
                encoded_len(&WorkspacePage {
                    projects: grouping(workspaces),
                    workspaces: workspaces.to_vec(),
                    next: None,
                })
            },
        )?;
        Ok(WorkspacePage {
            projects: grouping(&workspaces),
            workspaces,
            next,
        })
    }

    fn workspace(&self, grant: &Grant, id: &WorkspaceId) -> Answer<WorkspaceDetail> {
        let (row, project) = self.reachable_workspace(grant, id)?;
        let running = self
            .store
            .sessions(&row.id)
            .map_err(|_| unreadable())?
            .iter()
            .filter(|s| s.running)
            .count();
        let described = Projects {
            store: self.store,
            git: self.git,
        }
        .describe_workspace(row);
        Ok(WorkspaceDetail {
            workspace: summary(&described, running)?,
            project: ProjectSummary {
                id: local_id(&project.id)?,
                missing: !std::path::Path::new(&project.root_path).is_dir(),
                name: clip(&project.name, MAX_TEXT),
                remote: self.shareable_remote(&project.root_path),
            },
        })
    }

    fn sessions(&self, grant: &Grant, params: &SessionListParams) -> Answer<SessionPage> {
        let (workspace, _) = self.reachable_workspace(grant, &params.workspace)?;
        // Asked once for the whole list, so every session is judged against the same moment.
        let live: Option<Vec<SessionInfo>> = self.terminals.map(|host| host.list());
        let records = self
            .store
            .sessions(&workspace.id)
            .map_err(|_| unreadable())?;
        let terminals = match (&live, &params.cursor) {
            (Some(live), None) => self.other_terminals(&workspace.id, &records, live)?,
            _ => Vec::new(),
        };
        let resumable = if grant.allows(remote_proto::Scope::TerminalControl) {
            self.resumable(&records, &workspace.id, live.as_deref())
        } else {
            std::collections::HashSet::new()
        };
        let sessions = records
            .into_iter()
            .filter(|row| params.include_ended || row.running)
            .map(|row| {
                let resumable = resumable.contains(&row.id);
                session(row, &workspace.id, live.as_deref(), resumable)
            })
            .collect::<Answer<Vec<_>>>()?;
        let (sessions, next) = page(
            sessions,
            |s| s.id.as_str(),
            params.cursor.as_ref(),
            params.limit,
            |sessions| {
                encoded_len(&SessionPage {
                    sessions: sessions.to_vec(),
                    terminals: terminals.clone(),
                    next: None,
                })
            },
        )?;
        Ok(SessionPage {
            sessions,
            terminals,
            next,
        })
    }

    /// Which of a workspace's records, newest first, `session.resume` would start again, as the
    /// window's **Resume** decides: none when this facade starts nothing. Asked only for a grant
    /// that may resume: one that may only watch is told of none. A record still said to
    /// run whose terminal is gone counts as ended, since a resume settles it first.
    fn resumable(
        &self,
        records: &[SessionRow],
        workspace_id: &str,
        live: Option<&[SessionInfo]>,
    ) -> std::collections::HashSet<String> {
        let Some(starting) = self.starting else {
            return std::collections::HashSet::new();
        };
        let rows = records
            .iter()
            .cloned()
            .map(|mut row| {
                if process_state(&row, workspace_id, live).0 == ProcessState::Gone {
                    row.running = false;
                }
                row
            })
            .collect();
        crate::sessions::describe(rows, &starting.definitions())
            .into_iter()
            .filter(|record| record.resumable)
            .map(|record| record.id)
            .collect()
    }

    /// A conversation's record and its workspace, when the grant reaches that workspace's project.
    pub(crate) fn reachable_session(
        &self,
        grant: &Grant,
        id: &SessionRecordId,
    ) -> Answer<(SessionRow, WorkspaceRow)> {
        let row = self
            .store
            .session(id.as_str())
            .map_err(|_| unreadable())?
            .ok_or_else(RemoteError::not_found)?;
        let (workspace, _) = self.reachable_workspace(grant, &local_id(&row.workspace_id)?)?;
        Ok((row, workspace))
    }

    /// The daemon's terminals in this workspace that belong to none of its conversations.
    ///
    /// A terminal belongs to a conversation when a record of this workspace names it as its
    /// process, or when its own label names a record of this workspace (an earlier process of a
    /// resumed conversation). Its purpose comes from its labels and its activity run, never from
    /// its command line, which stays on the host with its arguments.
    fn other_terminals(
        &self,
        workspace_id: &str,
        records: &[SessionRow],
        live: &[SessionInfo],
    ) -> Answer<Vec<WorkspaceTerminal>> {
        let belongs = |info: &SessionInfo| {
            records.iter().any(|row| {
                row.pty_session_id.as_deref() == Some(info.id.0.as_str())
                    || info.labels.get(RECORD_LABEL) == Some(&row.id)
            })
        };
        live.iter()
            .filter(|info| {
                info.labels.get(WORKSPACE_LABEL).map(String::as_str) == Some(workspace_id)
            })
            .filter(|info| !belongs(info))
            .take(MAX_TERMINALS)
            .map(|info| {
                let harness = info
                    .labels
                    .get(HARNESS_LABEL)
                    .map(|harness| clip(harness, MAX_LABEL));
                let purpose = if harness.is_some() {
                    TerminalPurpose::Agent
                } else if info.labels.get(PROJECT_RUN_LABEL).map(String::as_str)
                    == Some(workspace_id)
                {
                    TerminalPurpose::RunCommand
                } else {
                    self.run_purpose(info.labels.get(RUN_LABEL))?
                };
                Ok(WorkspaceTerminal {
                    purpose,
                    program: clip(
                        &crate::activity::program_name(Some(&info.program)),
                        MAX_LABEL,
                    ),
                    harness,
                    terminal: terminal_summary(info)?,
                })
            })
            .collect()
    }

    /// What the activity run a terminal was started as says it is, when it was recorded.
    fn run_purpose(&self, run: Option<&String>) -> Answer<TerminalPurpose> {
        let Some(run) = run else {
            return Ok(TerminalPurpose::Other);
        };
        Ok(match self.store.run(run).map_err(|_| unreadable())? {
            Some(row) if row.kind == "shell" => TerminalPurpose::Shell,
            Some(row) if row.kind == "program" => TerminalPurpose::Program,
            _ => TerminalPurpose::Other,
        })
    }

    /// A page of a workspace's activity, oldest first. See [`ActivityPage`] for how the cursors
    /// walk, and [`activity`] for what of each event is shown.
    fn activity(&self, grant: &Grant, params: &ActivityListParams) -> Answer<ActivityPage> {
        let (workspace, _) = self.reachable_workspace(grant, &params.workspace)?;
        self.own_session(&workspace, params.session.as_ref())?;
        let filter = EventFilter {
            workspace_ids: std::slice::from_ref(&workspace.id),
            privacy_class: activity::SHOWN_CLASS,
            session_id: params.session.as_ref().map(SessionRecordId::as_str),
        };
        let bound = match &params.cursor {
            None => EventBound::Newest,
            Some(cursor) => {
                let (bound, seq) = activity_bound(cursor)?;
                // The event a cursor names must still be kept, with the same filter: otherwise
                // events may have gone from beside it, and the next page could skip some.
                if !self
                    .store
                    .event_matches(&filter, seq)
                    .map_err(|_| unreadable())?
                {
                    return Err(cursor_expired());
                }
                bound
            }
        };
        let window = self.activity_window(&filter, bound, page_size(params.limit))?;
        let older = match (window.first, bound) {
            // Walking forward from a cursor, the cursor's own event is older than this page.
            (Some(first), EventBound::After(_)) => Some(activity_cursor('o', first)?),
            (Some(first), _) if window.more => Some(activity_cursor('o', first)?),
            _ => None,
        };
        let newer = match (window.last, bound) {
            (Some(last), _) => Some(activity_cursor('n', last)?),
            // Nothing new since the cursor: the same position, to ask from again.
            (None, EventBound::After(seq)) => Some(activity_cursor('n', seq)?),
            (None, _) => None,
        };
        Ok(ActivityPage {
            events: window.events,
            older,
            newer,
        })
    }

    /// Up to `size` events on one side of `bound`, oldest first, as many as fit in a frame:
    /// those nearest the bound when not all do.
    fn activity_window(
        &self,
        filter: &EventFilter<'_>,
        bound: EventBound,
        size: usize,
    ) -> Answer<EventWindow> {
        // One more than a page says whether there is another, without a count query.
        let mut rows = self
            .store
            .events_window(filter, bound, size + 1)
            .map_err(|_| unreadable())?;
        let mut more = rows.len() > size;
        if more {
            match bound {
                // Oldest first: the extra one is the oldest, before the page.
                EventBound::Newest | EventBound::Before(_) => drop(rows.remove(0)),
                EventBound::After(_) => drop(rows.pop()),
            }
        }
        // Each event's sequence, for the cursors, beside what of it is shown.
        let mut events: Vec<(i64, Option<ActivityEvent>)> = rows
            .iter()
            .map(|row| (row.seq, activity::event(row)))
            .collect();
        let shown = |events: &[(i64, Option<ActivityEvent>)]| -> Vec<ActivityEvent> {
            events.iter().filter_map(|(_, e)| e.clone()).collect()
        };
        let size_of = |events: &[(i64, Option<ActivityEvent>)]| {
            encoded_len(&ActivityPage {
                events: shown(events),
                older: None,
                newer: None,
            })
        };
        let count = events.len();
        // Too many to fit: keep those nearest the cursor, as the extra row above was dropped.
        let fit = match bound {
            EventBound::Newest | EventBound::Before(_) => {
                fitting(count, |n| size_of(&events[count - n..]))?
            }
            EventBound::After(_) => fitting(count, |n| size_of(&events[..n]))?,
        };
        if fit < count {
            more = true;
            match bound {
                EventBound::Newest | EventBound::Before(_) => drop(events.drain(..count - fit)),
                EventBound::After(_) => events.truncate(fit),
            }
        }
        Ok(EventWindow {
            first: events.first().map(|(seq, _)| *seq),
            last: events.last().map(|(seq, _)| *seq),
            events: shown(&events),
            more,
        })
    }

    /// Where a subscription starts: the sequence number it follows on from, and the cursor
    /// naming it, when it names an event of the subscription's scope.
    ///
    /// After a cursor, from that cursor's event, on the same terms as `activity.list`: an event
    /// the host no longer keeps in that scope is `cursor_expired`. Without one, from the newest
    /// event recorded anywhere, so nothing recorded before the subscription is sent.
    pub fn subscription_start(
        &self,
        grant: &Grant,
        params: &ActivitySubscribeParams,
    ) -> Answer<(i64, Option<Cursor>)> {
        let workspaces =
            self.followed(grant, params.workspace.as_ref(), params.session.as_ref())?;
        let filter = EventFilter {
            workspace_ids: &workspaces,
            privacy_class: activity::SHOWN_CLASS,
            session_id: params.session.as_ref().map(SessionRecordId::as_str),
        };
        if let Some(cursor) = &params.after {
            let seq = match activity_bound(cursor)? {
                (EventBound::After(seq), _) => seq,
                // An `older` cursor walks back; there is nothing to follow from it.
                _ => {
                    return Err(RemoteError::new(
                        ErrorCode::InvalidRequest,
                        "Follow on from a `newer` cursor.",
                    ))
                }
            };
            if !self
                .store
                .event_matches(&filter, seq)
                .map_err(|_| unreadable())?
            {
                return Err(cursor_expired());
            }
            return Ok((seq, Some(cursor.clone())));
        }
        let Some(now) = self.store.newest_event_seq().map_err(|_| unreadable())? else {
            return Ok((0, None));
        };
        // The scope's newest up to that one, not any recorded since: those follow.
        let newest = self
            .store
            .events_window(&filter, EventBound::Before(now + 1), 1)
            .map_err(|_| unreadable())?;
        let newer = newest
            .first()
            .map(|row| activity_cursor('n', row.seq))
            .transpose()?;
        Ok((now, newer))
    }

    /// What a subscription's scope recorded after `after`, oldest first, as many as fit in a
    /// frame, and how far that got: past `after` whenever anything was recorded, even if none
    /// of it is shown. A workspace no longer on show to the grant is `not_found`.
    pub fn recorded_after(
        &self,
        grant: &Grant,
        workspace: Option<&WorkspaceId>,
        session: Option<&SessionRecordId>,
        after: i64,
    ) -> Answer<(Vec<ActivityEvent>, i64)> {
        let workspaces = self.followed(grant, workspace, session)?;
        let filter = EventFilter {
            workspace_ids: &workspaces,
            privacy_class: activity::SHOWN_CLASS,
            session_id: session.map(SessionRecordId::as_str),
        };
        let window = self.activity_window(&filter, EventBound::After(after), MAX_PAGE as usize)?;
        Ok((window.events, window.last.unwrap_or(after)))
    }

    /// The workspaces a subscription follows: the one it names, when the grant reaches it and
    /// the conversation is its own, or else every one on show that the grant reaches.
    fn followed(
        &self,
        grant: &Grant,
        workspace: Option<&WorkspaceId>,
        session: Option<&SessionRecordId>,
    ) -> Answer<Vec<String>> {
        let Some(workspace) = workspace else {
            return Ok(self
                .store
                .workspaces()
                .map_err(|_| unreadable())?
                .into_iter()
                .filter(|w| {
                    ProjectId::new(w.project_id.as_str()).is_ok_and(|id| grant.reaches(&id))
                })
                .map(|w| w.id)
                .collect());
        };
        let (workspace, _) = self.reachable_workspace(grant, workspace)?;
        self.own_session(&workspace, session)?;
        Ok(vec![workspace.id])
    }

    /// `not_found` unless `session`, when given, was recorded in `workspace`.
    fn own_session(
        &self,
        workspace: &WorkspaceRow,
        session: Option<&SessionRecordId>,
    ) -> Answer<()> {
        let Some(session) = session else {
            return Ok(());
        };
        let theirs = self
            .store
            .session(session.as_str())
            .map_err(|_| unreadable())?
            .is_some_and(|row| row.workspace_id == workspace.id);
        if theirs {
            Ok(())
        } else {
            Err(RemoteError::not_found())
        }
    }

    /// Approved entries only, newest first.
    ///
    /// Not gated on the project's "share memory with agents" switch, as `ys memory list` is.
    /// That switch decides what reaches *agents*; a remote client is the person themselves,
    /// whose desktop Memory view shows every approved entry either way. What gates this is the
    /// grant's `memory:read`, which nothing infers from the local switch.
    fn memory(&self, grant: &Grant, params: &MemoryListParams) -> Answer<MemoryPage> {
        let project = self.reachable_project(grant, &params.project)?;
        let notes = crate::memory::approved(self.store, &project.id)
            .map_err(|_| unreadable())?
            .into_iter()
            .map(|entry| {
                Ok(MemoryNote {
                    id: local_id::<MemoryId>(&entry.id)?,
                    project: params.project.clone(),
                    text: clip(&entry.text, MAX_NOTE),
                    author: clip(&entry.author, MAX_LABEL),
                    harness: entry.harness_id.map(|harness| clip(&harness, MAX_LABEL)),
                    created_at: entry.created_at,
                    updated_at: entry.updated_at,
                })
            })
            .collect::<Answer<Vec<_>>>()?;
        let (notes, next) = page(
            notes,
            |n| n.id.as_str(),
            params.cursor.as_ref(),
            params.limit,
            |notes| {
                encoded_len(&MemoryPage {
                    notes: notes.to_vec(),
                    next: None,
                })
            },
        )?;
        Ok(MemoryPage { notes, next })
    }

    /// Where a project's repository is fetched from, as another computer may be told it: see
    /// [`start::shareable_remote`]. Nothing for a project with no `origin`, or a folder gone.
    fn shareable_remote(&self, root: &str) -> Option<String> {
        let url = self
            .git
            .remote_url_as_set(std::path::Path::new(root), "origin")?;
        start::shareable_remote(&url)
    }

    /// A project on show whose id the grant reaches. Removed projects are not on show.
    pub(crate) fn reachable_project(&self, grant: &Grant, id: &ProjectId) -> Answer<ProjectRow> {
        if !grant.reaches(id) {
            return Err(RemoteError::not_found());
        }
        self.store
            .projects()
            .map_err(|_| unreadable())?
            .into_iter()
            .find(|p| p.id == id.as_str())
            .ok_or_else(RemoteError::not_found)
    }

    /// A workspace on show, and its project, when the grant reaches that project. Forgotten
    /// workspaces and removed projects' workspaces are not on show, as in the app's sidebar.
    pub(crate) fn reachable_workspace(
        &self,
        grant: &Grant,
        id: &WorkspaceId,
    ) -> Answer<(WorkspaceRow, ProjectRow)> {
        let row = self
            .store
            .workspace(id.as_str())
            .map_err(|_| unreadable())?
            .filter(|w| !w.forgotten)
            .ok_or_else(RemoteError::not_found)?;
        let project = self.reachable_project(grant, &local_id(&row.project_id)?)?;
        Ok((row, project))
    }
}

/// The store would not answer. Its error text stays on the host: it can name files.
pub(crate) fn unreadable() -> RemoteError {
    RemoteError::new(
        ErrorCode::Internal,
        "The host could not read its own records. Try again in a moment.",
    )
}

/// A local id as a protocol id. Local ids are UUIDs, so this only fails on a damaged database.
fn local_id<T: TryFrom<String>>(text: &str) -> Answer<T> {
    T::try_from(text.to_owned()).map_err(|_| unreadable())
}

fn summary(workspace: &projects::Workspace, running: usize) -> Answer<WorkspaceSummary> {
    Ok(WorkspaceSummary {
        id: local_id(&workspace.id)?,
        project: local_id(&workspace.project_id)?,
        name: clip(&workspace.name, MAX_TEXT),
        kind: match workspace.kind {
            projects::WorkspaceKind::Local => WorkspaceKind::Local,
            projects::WorkspaceKind::Worktree => WorkspaceKind::Worktree,
        },
        branch: workspace.head.as_ref().map(|head| BranchRef {
            label: clip(&head.label, MAX_TEXT),
            detached: head.detached,
            unborn: head.unborn,
        }),
        archived: workspace.archived,
        missing: workspace.missing,
        tasks: workspace
            .tasks
            .iter()
            .filter_map(task_link)
            .take(MAX_TASKS)
            .collect(),
        running_sessions: u32::try_from(running).unwrap_or(u32::MAX),
    })
}

/// The task as a client sees it, unless its link is too long to send whole.
fn task_link(task: &TaskRef) -> Option<TaskLink> {
    if task.url.len() > MAX_LINK || task.url.chars().any(char::is_control) {
        return None;
    }
    Some(TaskLink {
        source: serde_json::to_value(task.source)
            .ok()
            .and_then(|v| v.as_str().map(|source| clip(source, MAX_LABEL)))
            .unwrap_or_default(),
        key: clip(&task.key, MAX_TEXT),
        title: clip(&task.title, MAX_TEXT),
        url: task.url.clone(),
    })
}

/// One conversation, as its record and the daemon (if there is one) describe it.
///
/// The record and the daemon are matched by the PTY id the record keeps, and the daemon's session
/// must also carry this workspace's label: a terminal is never shown under a workspace it was not
/// started in.
fn session(
    row: SessionRow,
    workspace_id: &str,
    live: Option<&[SessionInfo]>,
    resumable: bool,
) -> Answer<SessionSummary> {
    let (process, terminal) = process_state(&row, workspace_id, live);
    Ok(SessionSummary {
        id: local_id::<SessionRecordId>(&row.id)?,
        workspace: local_id(&row.workspace_id)?,
        harness: clip(&row.harness_id, MAX_LABEL),
        model: row.model.map(|model| clip(&model, MAX_LABEL)),
        effort: row.effort.map(|effort| clip(&effort, MAX_LABEL)),
        title: clip(&row.title, MAX_TEXT),
        forked_from: row.forked_from.as_deref().map(local_id).transpose()?,
        started_at: row.started_at,
        ended_at: row.ended_at,
        exit_code: row.exit_code,
        process,
        terminal: terminal.map(terminal_summary).transpose()?,
        resumable,
    })
}

/// Whether a record's process runs, by the daemon's word when there is one, and its terminal.
fn process_state<'a>(
    row: &SessionRow,
    workspace_id: &str,
    live: Option<&'a [SessionInfo]>,
) -> (ProcessState, Option<&'a SessionInfo>) {
    let terminal = live.and_then(|live| {
        let pty = row.pty_session_id.as_deref()?;
        live.iter().find(|info| {
            info.id.0 == pty
                && info.labels.get(WORKSPACE_LABEL).map(String::as_str) == Some(workspace_id)
        })
    });
    let process = match (row.running, live, terminal) {
        (false, _, _) => ProcessState::Ended,
        (true, None, _) => ProcessState::Unknown,
        (true, Some(_), Some(info)) if info.state == SessionState::Running => ProcessState::Running,
        (true, Some(_), _) => ProcessState::Gone,
    };
    (process, terminal)
}

/// Activity from timing alone — whether and when it last printed — never from what it printed.
fn terminal_summary(info: &SessionInfo) -> Answer<TerminalSummary> {
    let (activity, exit_code) = match &info.state {
        SessionState::Exited { exit } => (TerminalActivity::Exited, Some(exit.code)),
        SessionState::Running if !info.has_output => (TerminalActivity::Starting, None),
        SessionState::Running if info.busy => (TerminalActivity::Busy, None),
        SessionState::Running => (TerminalActivity::Quiet, None),
    };
    Ok(TerminalSummary {
        id: local_id::<TerminalId>(&info.id.0)?,
        activity,
        idle_ms: info.idle_ms,
        size: TermSize {
            cols: info.size.cols,
            rows: info.size.rows,
        },
        exit_code,
    })
}

/// What [`HostFacade::activity_window`] read: the events shown, the first and last sequence
/// numbers read (shown or not), and whether more lay beyond.
struct EventWindow {
    events: Vec<ActivityEvent>,
    first: Option<i64>,
    last: Option<i64>,
    more: bool,
}

/// Activity cursors name an event by its sequence number, and which way to walk from it: `o`
/// for older, `n` for newer. Versioned like [`CURSOR_PREFIX`].
const ACTIVITY_CURSOR_PREFIX: &str = "a1.";

pub(crate) fn activity_cursor(direction: char, seq: i64) -> Answer<Cursor> {
    Cursor::new(format!("{ACTIVITY_CURSOR_PREFIX}{direction}{seq}")).map_err(|_| unreadable())
}

/// Where a cursor starts, and the event it names.
fn activity_bound(cursor: &Cursor) -> Answer<(EventBound, i64)> {
    let rest = cursor
        .as_str()
        .strip_prefix(ACTIVITY_CURSOR_PREFIX)
        .ok_or_else(cursor_expired)?;
    let seq = |digits: &str| {
        digits
            .parse::<i64>()
            .ok()
            .filter(|seq| *seq > 0)
            .ok_or_else(cursor_expired)
    };
    match rest.split_at_checked(1) {
        Some(("o", digits)) => seq(digits).map(|seq| (EventBound::Before(seq), seq)),
        Some(("n", digits)) => seq(digits).map(|seq| (EventBound::After(seq), seq)),
        _ => Err(cursor_expired()),
    }
}

fn cursor_expired() -> RemoteError {
    RemoteError::new(
        ErrorCode::CursorExpired,
        "The list changed since that page. Start again from the top.",
    )
}

/// Cursors name the last item a page held. Versioned, so a later change of scheme turns old
/// cursors into `cursor_expired` rather than into the wrong page.
const CURSOR_PREFIX: &str = "k1.";

/// One page of `items`, in their order, starting after the cursor's item: as many as asked, or
/// as many as fit when `size` (the encoded page holding those given) says fewer do.
///
/// An item that has gone since the cursor was issued leaves no way to know where the next page
/// starts, so that is `cursor_expired`: the client starts the list again rather than silently
/// missing or repeating items.
pub(crate) fn page<T>(
    items: Vec<T>,
    key: impl Fn(&T) -> &str,
    cursor: Option<&Cursor>,
    limit: Option<u32>,
    size: impl Fn(&[T]) -> usize,
) -> Answer<(Vec<T>, Option<Cursor>)> {
    let start = match cursor {
        None => 0,
        Some(cursor) => {
            let after = cursor
                .as_str()
                .strip_prefix(CURSOR_PREFIX)
                .ok_or_else(cursor_expired)?;
            items
                .iter()
                .position(|item| key(item) == after)
                .ok_or_else(cursor_expired)?
                + 1
        }
    };
    let asked = page_size(limit);
    let mut more = items.len() > start + asked;
    let mut items: Vec<T> = items.into_iter().skip(start).take(asked).collect();
    let fit = fitting(items.len(), |n| size(&items[..n]))?;
    if fit < items.len() {
        items.truncate(fit);
        more = true;
    }
    let next = match items.last() {
        Some(last) if more => {
            Some(Cursor::new(format!("{CURSOR_PREFIX}{}", key(last))).map_err(|_| unreadable())?)
        }
        _ => None,
    };
    Ok((items, next))
}

/// Room a frame keeps beside a page: the response's request id (at most
/// [`remote_proto::ids::MAX_ID_LEN`] bytes, none of them escaped), its field names and the
/// reply's `kind`, and the page's cursors (at most [`remote_proto::MAX_CURSOR_LEN`] bytes each).
const FRAME_RESERVE: usize = 1024;

/// The most an encoded page may take.
const PAGE_BUDGET: usize = remote_proto::MAX_CONTROL_FRAME - FRAME_RESERVE;

/// How many of `count` items a page can hold, from the end it starts at: the most for which
/// `size(n)`, the encoded page holding `n` of them, fits [`PAGE_BUDGET`].
///
/// One item always fits: every field it has is bounded, by an id's or the protocol's text limits
/// (see `tests::the_largest_item_of_every_list_fits_in_a_frame`). Should one ever not, that is an
/// internal error rather than a frame the client would have to refuse.
fn fitting(count: usize, size: impl Fn(usize) -> usize) -> Answer<usize> {
    if count == 0 || size(count) <= PAGE_BUDGET {
        return Ok(count);
    }
    if size(1) > PAGE_BUDGET {
        return Err(RemoteError::new(
            ErrorCode::Internal,
            "The host could not fit its answer in one message.",
        ));
    }
    // `low` items fit and `high` do not; a page only grows with each item.
    let (mut low, mut high) = (1, count);
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        if size(mid) <= PAGE_BUDGET {
            low = mid;
        } else {
            high = mid;
        }
    }
    Ok(low)
}

/// How many bytes `value` takes as JSON, counted without keeping them.
fn encoded_len(value: &impl Serialize) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    // Nothing in a reply fails to serialise (see `remote_proto::encode_response`).
    serde_json::to_writer(&mut count, value).map_or(usize::MAX, |()| count.0)
}

mod activity;
mod conversation;
pub mod host;
mod notification;
pub mod publish;
pub mod pull;
pub mod serve;
pub mod smoke;
pub mod start;
#[cfg(test)]
mod tests;
pub mod workflow;
