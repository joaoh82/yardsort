//! Turning "run this here" into a live PTY session.
//!
//! This is everything about launching that has nothing to do with a webview: choosing the
//! program, finding it on the *user's* `PATH`, labelling the session so it can be matched back
//! to its workspace, and writing the session record. The app and the `ys` CLI both come through
//! here, which is why it takes its collaborators explicitly rather than reaching for app state.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use pty_host::{LaunchPlan, PendingPrompt, SessionInfo, TermSize, TerminalHost};
use serde::Deserialize;
use specta::Type;

use crate::activity::{self, Continuation, LaunchedBy, Recorder, RunDraft, RunKind};
use crate::env::{EnvInfo, ShellEnv};
use crate::error::{IpcError, IpcResult};
use crate::harness::{self, HarnessOverride, LaunchValues, PromptTransport, SessionIdMode};
use crate::settings::ActivitySettings;
use crate::store::Store;

/// Which harness to start, and with what.
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessRequest {
    pub id: String,
    /// `None` or empty: let the harness use its own default.
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The first message. `None` or empty just opens the harness.
    pub prompt: Option<String>,
    /// The first message is a handoff packet Yardsort assembled (see `activity::handoff`),
    /// not the user's own task: it is sent like any prompt, but the session's record keeps no
    /// prompt, so the workspace's task — what Assist and the next packet read — stays the
    /// user's words.
    #[serde(default)]
    pub handoff: bool,
    /// Leave the project's memory out of this launch's first message, though the project shares
    /// it. The composer's per-launch opt-out; see `crate::memory`.
    #[serde(default)]
    pub skip_memory: bool,
    /// Give the approved entries only, without the request to propose more, and nothing at all
    /// when none is approved. For launches the user did not make by hand: a workflow that
    /// starts five reviewers must not leave five proposals about that one review.
    #[serde(default)]
    pub quiet_memory: bool,
    /// Do not tell this agent about the workspace's other conversations, though the project
    /// shares them: Alt-click on an agent button, or the composer's box. See
    /// `docs/design/29-conversation-context.md`.
    #[serde(default)]
    pub skip_context: bool,
    /// Sent to the agent after the first message, and only to the agent: the record keeps the
    /// message alone as the task. A fork's packet (see `activity::handoff`), which carries the
    /// project's memory already, so it goes in the memory's place.
    #[serde(default)]
    pub fork_packet: Option<String>,
}

/// What to run in a workspace.
pub enum Launch {
    /// The user's shell.
    Shell,
    Program {
        program: String,
        args: Vec<String>,
    },
    Harness(HarnessRequest),
}

/// Label carrying the id of the workspace a session belongs to.
pub const WORKSPACE_LABEL: &str = "workspace";
/// Labels recording which harness a session runs and the harness's own session id (when we
/// assigned one), so the session can be resumed or forked later.
pub const HARNESS_LABEL: &str = "harness";
pub const HARNESS_SESSION_LABEL: &str = "harnessSession";
/// Label carrying the id of the session record (see `sessions.rs`) a PTY session belongs to.
pub const RECORD_LABEL: &str = "record";
/// Label carrying the id of the activity run (see [`crate::activity`]) a PTY session is.
pub const RUN_LABEL: &str = "run";
/// Label saying who started a session: `app` or `cli` (see [`LaunchedBy`]). A window open on
/// the same daemon hears about every session, and shows the ones `ys` started as tabs.
pub const LAUNCHED_BY_LABEL: &str = "launchedBy";

/// The workspace of a session that `ys` started there, which a window open on the same profile
/// did not ask for and so has no tab for yet. `None` for anything else.
pub fn started_by_cli(session: &SessionInfo) -> Option<&str> {
    let by = session.labels.get(LAUNCHED_BY_LABEL)?;
    (by == LaunchedBy::Cli.as_str())
        .then(|| session.labels.get(WORKSPACE_LABEL).map(String::as_str))
        .flatten()
}
/// Label carrying the id of the workspace whose run command a PTY session is.
pub const PROJECT_RUN_LABEL: &str = "projectRun";
/// Label on an agent that was told about the workspace's other conversations, saying which:
/// "claude's conversation". Its tab says so.
pub const CONTEXT_LABEL: &str = "toldAbout";

/// What launching something needs: where sessions are recorded, what runs them, the user's
/// environment, and the harness definitions in force.
///
/// Built per call rather than held: the environment is resolved lazily and the settings are a
/// snapshot, so a launcher is a borrow of both for as long as one launch takes.
pub struct Launcher<'a> {
    pub store: &'a Store,
    pub host: &'a dyn TerminalHost,
    pub env: &'a Arc<ShellEnv>,
    pub harnesses: &'a [HarnessOverride],
    /// The user's standing instructions, given to every agent started here. See
    /// [`crate::instructions`].
    pub instructions: &'a [crate::instructions::InstructionOverride],
    /// Whether launches are recorded as activity, and who to say launched them.
    pub activity: &'a ActivitySettings,
    pub launched_by: LaunchedBy,
    /// This profile's data directory: where a harness's hooks are told to report to.
    pub data_dir: &'a Path,
}

impl Launcher<'_> {
    /// Start or focus the project's run command. Caller serializes concurrent starts.
    pub fn project_run(&self, workspace_id: &str, size: TermSize) -> IpcResult<SessionInfo> {
        let workspace = self.store.workspace(workspace_id)?.ok_or_else(|| {
            crate::error::IpcError::new("unknown_workspace", "That workspace no longer exists.")
        })?;
        if workspace.archived
            || workspace.forgotten
            || !std::path::Path::new(&workspace.path).is_dir()
        {
            return Err(IpcError::new(
                "workspace_missing",
                "Restore this workspace before running its command.",
            ));
        }
        if let Some(session) = self.host.list().into_iter().find(|session| {
            session.labels.get(PROJECT_RUN_LABEL).map(String::as_str) == Some(workspace_id)
                && matches!(session.state, pty_host::SessionState::Running)
        }) {
            return Ok(session);
        }
        let command =
            crate::project_automation::ProjectAutomation::load(self.store, &workspace.project_id)?
                .run
                .ok_or_else(|| {
                    crate::error::IpcError::new(
                        "no_run_command",
                        "Configure a run command in Project settings first.",
                    )
                })?;
        let mut resolved = resolve_launch(
            Launch::Program {
                program: command.program,
                args: command.args,
            },
            &[],
        )?;
        resolved
            .labels
            .insert(PROJECT_RUN_LABEL.into(), workspace_id.to_owned());
        resolved
            .labels
            .insert(WORKSPACE_LABEL.into(), workspace_id.to_owned());
        let draft = RunDraft {
            workspace_id: workspace_id.to_owned(),
            session_id: None,
            kind: RunKind::Program,
            harness_id: None,
            harness_session_id: None,
            model: None,
            effort: None,
            program: activity::program_name(resolved.program.as_deref()),
            continuation: Continuation::Fresh,
        };
        Ok(self
            .start_recorded(resolved, Some(workspace.path), size, &draft)?
            .0)
    }

    /// Start something in a workspace's folder, labelled so it can be matched back to it.
    pub fn in_workspace(
        &self,
        workspace_id: &str,
        launch: Launch,
        size: TermSize,
    ) -> IpcResult<SessionInfo> {
        let workspace = self.store.workspace(workspace_id)?.ok_or_else(|| {
            IpcError::new("unknown_workspace", "That workspace no longer exists.")
        })?;
        if !std::path::Path::new(&workspace.path).is_dir() {
            return Err(IpcError::new(
                "workspace_missing",
                format!("{} does not exist any more.", workspace.path),
            ));
        }
        // A first message gets the project's approved memory after it, when the project shares
        // it — except a handoff, whose packet carries it already, and a launch that opted out.
        // A fork's packet goes there instead, and carries the memory itself. Either goes to the
        // agent only: the record keeps the user's own words as the task.
        let memory = match &launch {
            Launch::Harness(HarnessRequest {
                fork_packet: Some(packet),
                ..
            }) if !packet.trim().is_empty() => Some(packet.clone()),
            Launch::Harness(request)
                if !request.handoff
                    && !request.skip_memory
                    && request
                        .prompt
                        .as_deref()
                        .is_some_and(|p| !p.trim().is_empty()) =>
            {
                if request.quiet_memory {
                    crate::memory::notes_section(self.store, &workspace.project_id)?
                } else {
                    crate::memory::prompt_section(self.store, &workspace.project_id)?
                }
            }
            _ => None,
        };
        // An agent started beside other conversations is told it can read them, when the project
        // shares them. Read now, so the note names them as they stand.
        let note = match &launch {
            Launch::Harness(request) if !request.skip_context => {
                let sources =
                    crate::usage::logs::Sources::from_env(&|name| self.env.vars.get(name).cloned());
                activity::digest::note_for(
                    self.store,
                    &workspace,
                    None,
                    &sources,
                    crate::store::now_ms(),
                )?
            }
            _ => None,
        };
        // A new agent is told the project has smoke tests — so it can run and write them — when
        // the worktree has a `.yardsort/tests` folder or the project has a test environment set,
        // about `ys workspace done` when a trigger in the workspace listens for it, and about
        // `ys pr track` when the project's checkout holds other repositories. Like
        // memory, only for a fresh harness first message: a handoff or a fork already knows.
        let pointers = match &launch {
            Launch::Harness(request)
                if request.fork_packet.is_none()
                    && !request.handoff
                    && request
                        .prompt
                        .as_deref()
                        .is_some_and(|p| !p.trim().is_empty()) =>
            {
                let worktree = std::path::Path::new(&workspace.path);
                let has_env = !self
                    .store
                    .project_test_env(&workspace.project_id)?
                    .is_empty();
                let smoke = (crate::smoke::dir(worktree).is_dir() || has_env)
                    .then_some(crate::smoke::LAUNCH_SECTION);
                let done = crate::trigger::listens_for(
                    self.store,
                    &workspace.id,
                    crate::trigger::TriggerEvent::WorkspaceDone,
                )?
                .then_some(crate::trigger::DONE_SECTION);
                // A project whose checkout holds other repositories: the agent is told how a
                // pull request it opens in one of them gets followed here.
                let elsewhere = self
                    .store
                    .project(&workspace.project_id)?
                    .and_then(|project| {
                        crate::tracked::launch_section(
                            std::path::Path::new(&project.root_path),
                            std::path::Path::new(&workspace.path),
                        )
                    });
                let pointers: Vec<&str> = [smoke, done, elsewhere.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect();
                (!pointers.is_empty()).then(|| pointers.join("\n\n"))
            }
            _ => None,
        };
        // Every new agent is given the user's standing instructions, whatever started it.
        let instructions = match &launch {
            Launch::Harness(request) => {
                crate::instructions::section_for(self.instructions, &request.id)
            }
            _ => None,
        };
        let mut resolved = resolve_launch_with(
            launch,
            self.harnesses,
            &Extras {
                instructions: instructions.as_deref(),
                memory: memory.as_deref(),
                smoke: pointers.as_deref(),
                note: note.as_ref(),
            },
        )?;
        resolved
            .labels
            .insert(WORKSPACE_LABEL.to_owned(), workspace_id.to_owned());
        // A harness conversation gets a record, so it can be resumed after its process is gone.
        let record_id = resolved
            .record
            .is_some()
            .then(|| uuid::Uuid::new_v4().to_string());
        if let Some(id) = &record_id {
            resolved.labels.insert(RECORD_LABEL.to_owned(), id.clone());
        }
        let draft = resolved.record.take();
        let run = RunDraft {
            workspace_id: workspace_id.to_owned(),
            // The record is written after the spawn, so the run is linked to it afterwards.
            session_id: None,
            kind: match (&resolved.program, &draft) {
                (None, _) => RunKind::Shell,
                (Some(_), Some(_)) => RunKind::Harness,
                (Some(_), None) => RunKind::Program,
            },
            harness_id: draft.as_ref().map(|d| d.harness_id.clone()),
            harness_session_id: draft.as_ref().and_then(|d| d.harness_session_id.clone()),
            model: draft.as_ref().and_then(|d| d.model.clone()),
            effort: draft.as_ref().and_then(|d| d.effort.clone()),
            program: activity::program_name(resolved.program.as_deref()),
            continuation: Continuation::Fresh,
        };
        let (session, run_id) = self.start_recorded(resolved, Some(workspace.path), size, &run)?;
        if let (Some(id), Some(draft)) = (record_id, draft) {
            self.store.add_session(&crate::store::NewSession {
                id: &id,
                workspace_id,
                harness_id: &draft.harness_id,
                model: draft.model.as_deref(),
                effort: draft.effort.as_deref(),
                harness_session_id: draft.harness_session_id.as_deref(),
                title: &draft.title,
                forked_from: draft.forked_from.as_deref(),
                pty_session_id: &session.id.0,
                prompt: draft.prompt.as_deref(),
            })?;
            if draft.given_instructions {
                self.store.set_session_given_instructions(&id, true)?;
            }
            if let Some(run_id) = &run_id {
                self.recorder().link_session(run_id, &id);
            }
            self.settle_record(&session);
        }
        Ok(session)
    }

    /// The activity recorder for this launcher's settings and client.
    pub fn recorder(&self) -> Recorder<'_> {
        Recorder::new(self.store, self.activity, self.launched_by)
    }

    /// Spawn a resolved launch as a recorded run: the run row is written before the spawn, the
    /// PTY id attached after, and a spawn that fails is recorded as such. Returns the session
    /// and the run id — `None` when recording is off, or could not be done; the launch is never
    /// the one to pay for that.
    pub fn start_recorded(
        &self,
        mut resolved: ResolvedLaunch,
        cwd: Option<String>,
        size: TermSize,
        draft: &RunDraft,
    ) -> IpcResult<(SessionInfo, Option<String>)> {
        let recorder = self.recorder();
        let run_id = recorder.begin(draft);
        if let Some(run_id) = &run_id {
            resolved.labels.insert(RUN_LABEL.to_owned(), run_id.clone());
        }
        // A recorded launch of a harness with an adapter, when asked, is given the means to
        // report what it does. Only a recorded one: a run is what the reports are linked to. A
        // refusal is a counted diagnostic, and the launch goes ahead without.
        let capture = run_id.as_ref().and_then(|_| {
            let armed = match draft.harness_id.as_deref() {
                Some(activity::claude::HARNESS_ID) if self.activity.capture_claude => (
                    activity::claude::arm(&mut resolved.args, self.data_dir).map(|_| ()),
                    activity::claude::METHOD,
                ),
                Some(activity::codex::HARNESS_ID) if self.activity.capture_codex => {
                    let home =
                        activity::codex::codex_home(&|name| self.env.vars.get(name).cloned());
                    (
                        activity::codex::arm(&mut resolved.args, self.data_dir, home.as_deref()),
                        activity::codex::METHOD_NOTIFY,
                    )
                }
                Some(activity::opencode::HARNESS_ID) if self.activity.capture_opencode => {
                    let existing = self.env.vars.get(activity::opencode::CONFIG_ENV).cloned();
                    // OpenCode 2 is armed differently from 1, and only the program can say
                    // which it is.
                    let folder = cwd
                        .as_deref()
                        .map(std::path::PathBuf::from)
                        .filter(|dir| dir.is_dir())
                        .unwrap_or_else(std::env::temp_dir);
                    let major = resolved.program.as_deref().and_then(|program| {
                        activity::opencode::major_version(self.env, program, &folder)
                    });
                    (
                        activity::opencode::arm(
                            &mut resolved.args,
                            self.data_dir,
                            existing.as_deref(),
                            major,
                        )
                        .map(|variable| resolved.env.push(variable)),
                        activity::opencode::METHOD,
                    )
                }
                // Grok's session directory is read, not written to: nothing to give the
                // launch, only the run to mark as one whose files will be read.
                Some(activity::grok::HARNESS_ID) if self.activity.capture_grok => {
                    (Ok(()), activity::grok::METHOD)
                }
                Some(activity::cursor::HARNESS_ID) if self.activity.capture_cursor => (
                    activity::cursor::arm(&mut resolved.args, self.data_dir).map(|_| ()),
                    activity::cursor::METHOD,
                ),
                Some(harness @ (activity::pi::PI | activity::pi::OMP))
                    if (harness == activity::pi::PI && self.activity.capture_pi)
                        || (harness == activity::pi::OMP && self.activity.capture_omp) =>
                {
                    (
                        activity::pi::arm(&mut resolved.args, self.data_dir, harness).map(|_| ()),
                        activity::pi::METHOD,
                    )
                }
                _ => return None,
            };
            match armed {
                (Ok(()), method) => Some(method),
                (Err(why), _) => {
                    eprintln!("activity: {} not armed: {why}", draft.program);
                    let _ = self.store.bump_diagnostic("hooks_not_armed", Some(&why));
                    None
                }
            }
        });
        match self.start(resolved, cwd, size) {
            Ok(session) => {
                if let Some(run_id) = &run_id {
                    recorder.spawned(run_id, draft, &session.id.0, capture);
                    // The process may be gone already — a shell script that exits at once — in
                    // which case its exit was announced to a PTY id nothing was linked to yet.
                    // Ask now, for every kind of launch; the conversation's record gets the same
                    // treatment from `settle_record` once it exists.
                    if let Ok(SessionInfo {
                        state: pty_host::SessionState::Exited { exit },
                        ..
                    }) = self.host.info(&session.id)
                    {
                        activity::record_exit(
                            self.store,
                            &session.id.0,
                            &activity::ExitFacts::from(&exit),
                            activity::Via::Settle,
                        );
                    }
                }
                Ok((session, run_id))
            }
            Err(error) => {
                if let Some(run_id) = &run_id {
                    recorder.spawn_failed(run_id, draft, &error.message);
                }
                Err(error)
            }
        }
    }

    /// See [`settle_record`].
    pub fn settle_record(&self, session: &SessionInfo) {
        settle_record(self.store, self.host, session);
    }

    /// Spawn a resolved launch. A prompt that travels over stdin rides along in the plan, and the
    /// host types it in once the program is ready — nothing here has to stay alive to see it land.
    pub fn start(
        &self,
        resolved: ResolvedLaunch,
        cwd: Option<String>,
        size: TermSize,
    ) -> IpcResult<SessionInfo> {
        let mut plan = launch_plan(self.env, resolved.program, resolved.args, cwd, size)?;
        // A workspace launch is told which run, workspace and conversation it is, so that a
        // program — or, later, a hook it runs — can say so. Ids only, appended to the user's
        // environment; nothing is taken out of it.
        for (label, variable) in [
            (RUN_LABEL, activity::RUN_ENV),
            (WORKSPACE_LABEL, activity::WORKSPACE_ENV),
            (RECORD_LABEL, activity::RECORD_ENV),
        ] {
            if let Some(value) = resolved.labels.get(label) {
                plan.env.push((variable.to_owned(), value.clone()));
            }
        }
        plan.env.extend(resolved.env);
        plan.labels = resolved.labels;
        plan.labels.insert(
            LAUNCHED_BY_LABEL.to_owned(),
            self.launched_by.as_str().to_owned(),
        );
        plan.prompt = resolved.paste_when_ready;
        Ok(self.host.spawn(plan)?)
    }
}

/// A program can exit before its record exists, in which case the exit event found nothing to
/// update. Call this once the record is written to catch up.
///
/// Free-standing, and not a [`Launcher`] method only: settling a record needs the store and the
/// host but never the environment, and resolving the environment is expensive.
pub fn settle_record(store: &Store, host: &dyn TerminalHost, session: &SessionInfo) {
    if let Ok(SessionInfo {
        state: pty_host::SessionState::Exited { exit },
        ..
    }) = host.info(&session.id)
    {
        let _ = store.end_session_by_pty(&session.id.0, Some(i64::from(exit.code)));
        activity::record_exit(
            store,
            &session.id.0,
            &activity::ExitFacts::from(&exit),
            activity::Via::Settle,
        );
    }
}

type Labels = std::collections::BTreeMap<String, String>;

/// A [`Launch`] made concrete.
pub struct ResolvedLaunch {
    /// `None` runs the user's shell.
    pub program: Option<String>,
    pub args: Vec<String>,
    pub labels: Labels,
    /// A prompt to paste once the program is up, instead of passing it as an argument.
    pub paste_when_ready: Option<PendingPrompt>,
    /// For a new harness conversation: what to remember about it.
    pub record: Option<RecordDraft>,
    /// Variables for this launch alone, appended to the user's environment: an adapter's
    /// configuration, for a harness that takes it that way.
    pub env: Vec<(String, String)>,
}

/// What a session record needs beyond the ids chosen at spawn time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordDraft {
    pub harness_id: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub harness_session_id: Option<String>,
    pub title: String,
    pub forked_from: Option<String>,
    /// The whole first message, if there was one.
    pub prompt: Option<String>,
    /// The standing instructions went to the agent, in its background context or its message.
    pub given_instructions: bool,
}

/// The start of the first message, as a one-line title.
pub fn title_from_prompt(prompt: Option<&str>) -> String {
    let line = prompt
        .and_then(|p| p.lines().map(str::trim).find(|l| !l.is_empty()))
        .unwrap_or("");
    let mut title: String = line.chars().take(80).collect();
    if line.chars().count() > 80 {
        title.push('…');
    }
    title
}

/// The longest prompt we will put on a command line. Beyond this the OS may refuse to start the
/// process at all (Windows caps a whole command line near 32 K characters; Linux caps a single
/// argument at 128 KiB), so such prompts are pasted instead.
const MAX_ARGV_PROMPT: usize = if cfg!(windows) { 24_000 } else { 100_000 };

/// Upper bound for portable-pty's Windows quoting. Reserve space for the resolved
/// executable, wrappers and activity flags added after the harness templates expand.
fn fits_windows_command_line(args: &[String]) -> bool {
    let units: usize = args
        .iter()
        .map(|arg| {
            // Space, enclosing quotes and at most one extra escape per quote or backslash.
            3 + arg.encode_utf16().count()
                + arg.bytes().filter(|b| matches!(b, b'"' | b'\\')).count()
        })
        .sum();
    units <= 30_000
}

/// Turn a [`Launch`] into a program, its argv and the labels describing it.
pub fn resolve_launch(launch: Launch, overrides: &[HarnessOverride]) -> IpcResult<ResolvedLaunch> {
    resolve_launch_with(launch, overrides, &Extras::default())
}

/// What a harness launch is given beside the user's first message. See [`resolve_launch_with`].
#[derive(Default)]
pub struct Extras<'a> {
    /// The user's standing instructions for this harness ([`crate::instructions`]).
    pub instructions: Option<&'a str>,
    /// The project's memory, or a fork's packet in its place.
    pub memory: Option<&'a str>,
    /// Pointers: to the smoke tests, `ys workspace done` and `ys pr track`.
    pub smoke: Option<&'a str>,
    /// The note about the workspace's other conversations.
    pub note: Option<&'a activity::digest::Note>,
}

/// As [`resolve_launch`], with `memory` and the `smoke` pointers added after a harness's first
/// message, and the standing `instructions` and the `note` about the workspace's other
/// conversations given as background context where the harness takes it, or after the first
/// message where it does not. The agent receives all of it; the record keeps only the first
/// message, as the task. A launch with neither background context nor a first message has
/// nowhere to put the instructions or the note, and goes without.
pub fn resolve_launch_with(
    launch: Launch,
    overrides: &[HarnessOverride],
    extras: &Extras<'_>,
) -> IpcResult<ResolvedLaunch> {
    let Extras {
        instructions,
        memory,
        smoke,
        note,
    } = *extras;
    let mut labels = Labels::new();
    Ok(match launch {
        Launch::Shell => ResolvedLaunch {
            program: None,
            args: vec![],
            labels,
            paste_when_ready: None,
            record: None,
            env: vec![],
        },
        Launch::Program { program, args } => ResolvedLaunch {
            program: Some(program),
            args,
            labels,
            paste_when_ready: None,
            record: None,
            env: vec![],
        },
        Launch::Harness(request) => {
            let mut def = harness::find(&request.id, overrides).ok_or_else(|| {
                IpcError::new("unknown_harness", "That harness is not configured.")
            })?;
            let prompt = request.prompt.filter(|p| !p.trim().is_empty());
            let in_background = !def.context_args.is_empty();
            let background = note.filter(|_| in_background);
            let after = note
                .filter(|_| background.is_none() && prompt.is_some())
                .map(activity::digest::note_section);
            let instructions_after = instructions.filter(|_| !in_background);
            // What the agent is given: the first message, then the standing instructions, the
            // memory and the note after it. A fork's packet stands in the memory's place, and is
            // sent even without a message; memory itself is only looked up for a first message,
            // so it never goes alone, and neither do the instructions.
            let sent = (prompt.is_some() || memory.is_some() || smoke.is_some()).then(|| {
                [
                    // Keep a promptless fork's packet heading first so the digest
                    // recognises the entire message as generated.
                    prompt.as_deref().or(memory),
                    instructions_after,
                    memory.filter(|_| prompt.is_some()),
                    smoke,
                    after.as_deref(),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("\n\n")
            });
            if let Some(told) = background.or(note.filter(|_| after.is_some())) {
                labels.insert(CONTEXT_LABEL.to_owned(), told.about.clone());
            }
            let context = crate::instructions::background(
                instructions.filter(|_| in_background),
                background.map(|note| note.text.as_str()),
            );
            // The background context shares the command line with the message, so a message that
            // would only fit without it is typed in instead.
            let context_len = context.as_ref().map_or(0, String::len);
            if sent
                .as_ref()
                .is_some_and(|p| p.len() + context_len > MAX_ARGV_PROMPT)
            {
                def.prompt_transport = PromptTransport::Stdin;
            }
            let session_id = (def.session_id_mode == SessionIdMode::Assigned)
                .then(|| uuid::Uuid::new_v4().to_string());
            let given = |value: Option<String>| value.filter(|v| !v.trim().is_empty());
            let (model, effort) = (given(request.model), given(request.effort));
            let values = LaunchValues {
                prompt: sent.clone(),
                model: model.clone(),
                effort: effort.clone(),
                session_id: session_id.clone(),
                new_session_id: None,
                context,
            };
            let mut args = def.start_args(&values);
            if cfg!(windows)
                && sent.is_some()
                && def.prompt_transport == PromptTransport::Argv
                && !fits_windows_command_line(&args)
            {
                def.prompt_transport = PromptTransport::Stdin;
                args = def.start_args(&values);
            }
            labels.insert(HARNESS_LABEL.to_owned(), def.id.clone());
            if let Some(session_id) = &session_id {
                labels.insert(HARNESS_SESSION_LABEL.to_owned(), session_id.clone());
            }
            let record = RecordDraft {
                harness_id: def.id.clone(),
                model,
                effort,
                harness_session_id: session_id,
                title: if request.handoff {
                    "Handoff".to_owned()
                } else {
                    title_from_prompt(prompt.as_deref())
                },
                forked_from: None,
                prompt: prompt.clone().filter(|_| !request.handoff),
                given_instructions: instructions.is_some() && (in_background || sent.is_some()),
            };
            ResolvedLaunch {
                program: Some(def.command.clone()),
                args,
                labels,
                paste_when_ready: sent
                    .filter(|_| def.prompt_transport == PromptTransport::Stdin)
                    .map(|text| PendingPrompt {
                        text,
                        quiet_ms: def.stdin_ready_ms,
                    }),
                record: Some(record),
                env: vec![],
            }
        }
    })
}

/// Turn a request into a concrete plan: pick the program, find it on the *user's* `PATH`, and
/// hand the process the user's environment.
fn launch_plan(
    env: &Arc<ShellEnv>,
    program: Option<String>,
    args: Vec<String>,
    cwd: Option<String>,
    size: TermSize,
) -> IpcResult<LaunchPlan> {
    let cwd = cwd
        .map(PathBuf::from)
        .or_else(|| env.home_dir())
        .filter(|dir| dir.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .ok_or_else(|| IpcError::new("bad_cwd", "no usable working directory"))?;

    let (program, args) = match program {
        Some(program) => (program, args),
        None => env.default_shell(),
    };

    let resolved = env.find_program(&program, &cwd).ok_or_else(|| {
        IpcError::new(
            "program_not_found",
            format!(
                "`{program}` was not found on PATH ({} entries, from {:?}).",
                EnvInfo::from(&**env).path_entries,
                env.source
            ),
        )
    })?;
    let (program, args) = wrap_for_platform(resolved, args);

    Ok(LaunchPlan {
        program,
        args,
        cwd: Some(cwd),
        env: env
            .vars
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        // The resolved environment is complete; nothing from the GUI process should leak in.
        clear_env: env.replaces_inherited(),
        size,
        labels: Default::default(),
        prompt: None,
    })
}

/// npm-installed CLIs on Windows are `.cmd` shims, which only `cmd.exe` can run.
fn wrap_for_platform(program: PathBuf, args: Vec<String>) -> (String, Vec<String>) {
    let path = program.to_string_lossy().into_owned();
    let is_batch = cfg!(windows)
        && program
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
    if is_batch {
        let mut wrapped = vec!["/D".to_owned(), "/C".to_owned(), path];
        wrapped.extend(args);
        ("cmd.exe".to_owned(), wrapped)
    } else {
        (path, args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::EnvSource;

    fn process_env() -> Arc<ShellEnv> {
        Arc::new(ShellEnv {
            vars: std::env::vars().collect(),
            source: EnvSource::Process,
            warning: None,
        })
    }

    const SIZE: TermSize = TermSize { cols: 80, rows: 24 };

    #[test]
    fn unknown_programs_fail_with_a_useful_error() {
        let err = launch_plan(
            &process_env(),
            Some("yardsort-no-such-program".into()),
            vec![],
            None,
            SIZE,
        )
        .unwrap_err();
        assert_eq!(err.code, "program_not_found");
        assert!(err.message.contains("yardsort-no-such-program"));
    }

    #[test]
    fn no_program_means_the_users_shell_in_a_real_directory() {
        let plan = launch_plan(&process_env(), None, vec![], None, SIZE).unwrap();
        assert!(PathBuf::from(&plan.program).is_absolute() || plan.program == "cmd.exe");
        assert!(plan.cwd.unwrap().is_dir());
        assert_eq!(
            plan.clear_env,
            cfg!(unix),
            "a process-sourced env replaces the inherited one on Unix, and is layered on Windows"
        );
    }

    #[test]
    fn a_missing_cwd_falls_back_instead_of_failing() {
        let cwd = Some("/definitely/not/a/real/dir".to_owned());
        let plan = launch_plan(&process_env(), None, vec![], cwd, SIZE).unwrap();
        assert!(plan.cwd.unwrap().is_dir());
    }

    #[test]
    fn a_harness_launch_is_labelled_and_gets_a_session_id_when_the_harness_takes_one() {
        let request = |id: &str| HarnessRequest {
            id: id.into(),
            model: Some("opus".into()),
            effort: None,
            prompt: Some("fix it".into()),
            handoff: false,
            skip_memory: false,
            quiet_memory: false,
            skip_context: false,
            fork_packet: None,
        };
        let claude = resolve_launch(Launch::Harness(request("claude")), &[]).unwrap();
        assert_eq!(claude.program.as_deref(), Some("claude"));
        let session = &claude.labels[HARNESS_SESSION_LABEL];
        assert_eq!(
            claude.args,
            ["--model", "opus", "--session-id", session, "--", "fix it"]
        );
        assert_eq!(claude.labels[HARNESS_LABEL], "claude");
        assert!(
            claude.paste_when_ready.is_none(),
            "argv harnesses take the prompt as an argument"
        );

        let codex = resolve_launch(Launch::Harness(request("codex")), &[]).unwrap();
        assert_eq!(codex.args, ["-m", "opus", "--", "fix it"]);
        assert!(
            !codex.labels.contains_key(HARNESS_SESSION_LABEL),
            "codex picks its own id"
        );

        let err = resolve_launch(Launch::Harness(request("nope")), &[])
            .err()
            .unwrap();
        assert_eq!(err.code, "unknown_harness");
    }

    #[test]
    fn stdin_harnesses_and_oversized_prompts_are_pasted_not_passed() {
        let request = |prompt: String| HarnessRequest {
            id: "claude".into(),
            model: None,
            effort: None,
            prompt: Some(prompt),
            handoff: false,
            skip_memory: false,
            quiet_memory: false,
            skip_context: false,
            fork_packet: None,
        };
        let stdin = [HarnessOverride {
            id: "claude".into(),
            prompt_transport: Some(PromptTransport::Stdin),
            stdin_ready_ms: Some(700),
            ..Default::default()
        }];
        let pasted = resolve_launch(Launch::Harness(request("hello".into())), &stdin).unwrap();
        assert!(!pasted.args.contains(&"hello".to_owned()));
        let pending = pasted.paste_when_ready.unwrap();
        assert_eq!((pending.text.as_str(), pending.quiet_ms), ("hello", 700));

        let huge = "x".repeat(MAX_ARGV_PROMPT + 1);
        let fallback = resolve_launch(Launch::Harness(request(huge.clone())), &[]).unwrap();
        assert!(
            fallback.args.iter().all(|arg| arg.len() < 100),
            "kept off the command line"
        );
        assert_eq!(fallback.paste_when_ready.unwrap().text, huge);

        let blank = resolve_launch(Launch::Harness(request("   ".into())), &stdin).unwrap();
        assert!(
            blank.paste_when_ready.is_none(),
            "nothing to say means nothing to paste"
        );
    }

    /// A host that spawns nothing and keeps the plans it was given, for looking at what a
    /// launch would have run with. With `exited` set, every session it is asked about has
    /// already ended that way — the process that was gone before the spawn even returned.
    #[derive(Default)]
    struct PlanCatcher {
        plans: std::sync::Mutex<Vec<LaunchPlan>>,
        exited: Option<pty_host::ExitInfo>,
    }

    impl TerminalHost for PlanCatcher {
        fn spawn(&self, plan: LaunchPlan) -> pty_host::Result<SessionInfo> {
            let info = SessionInfo {
                id: pty_host::SessionId(format!("fake-{}", self.plans.lock().unwrap().len())),
                program: plan.program.clone(),
                args: plan.args.clone(),
                cwd: plan.cwd.clone(),
                pid: None,
                size: plan.size,
                labels: plan.labels.clone(),
                state: pty_host::SessionState::Running,
                has_output: false,
                busy: false,
                busy_ms: 0,
                idle_ms: 0,
                last_work: None,
            };
            self.plans.lock().unwrap().push(plan);
            Ok(info)
        }
        fn attach(
            &self,
            _: &pty_host::SessionId,
            _: pty_host::OutputSink,
        ) -> pty_host::Result<pty_host::AttachmentId> {
            unimplemented!()
        }
        fn detach(
            &self,
            _: &pty_host::SessionId,
            _: pty_host::AttachmentId,
        ) -> pty_host::Result<()> {
            unimplemented!()
        }
        fn write(&self, _: &pty_host::SessionId, _: &[u8]) -> pty_host::Result<()> {
            unimplemented!()
        }
        fn paste(&self, _: &pty_host::SessionId, _: &str) -> pty_host::Result<()> {
            unimplemented!()
        }
        fn resize(&self, _: &pty_host::SessionId, _: TermSize) -> pty_host::Result<()> {
            unimplemented!()
        }
        fn kill(&self, _: &pty_host::SessionId) -> pty_host::Result<()> {
            unimplemented!()
        }
        fn remove(&self, _: &pty_host::SessionId) -> pty_host::Result<()> {
            unimplemented!()
        }
        fn info(&self, id: &pty_host::SessionId) -> pty_host::Result<SessionInfo> {
            let Some(exit) = &self.exited else {
                return Err(pty_host::HostError::UnknownSession(id.clone()));
            };
            Ok(SessionInfo {
                id: id.clone(),
                program: String::new(),
                args: Vec::new(),
                cwd: None,
                pid: None,
                size: TermSize::DEFAULT,
                labels: Default::default(),
                state: pty_host::SessionState::Exited { exit: exit.clone() },
                has_output: true,
                busy: false,
                busy_ms: 0,
                idle_ms: 0,
                last_work: None,
            })
        }
        fn list(&self) -> Vec<SessionInfo> {
            Vec::new()
        }
    }

    /// A store with one project whose `local` workspace is a real (temporary) directory.
    fn workspace_in(dir: &std::path::Path, store: &Store) -> String {
        store
            .add_project(
                &dir.file_name().unwrap().to_string_lossy(),
                &dir.to_string_lossy(),
            )
            .unwrap();
        store
            .workspaces()
            .unwrap()
            .into_iter()
            .find(|w| w.path == dir.to_string_lossy())
            .unwrap()
            .id
    }

    /// `sh -c <script>`, or `cmd.exe /C <script>`, as a program launch.
    fn script(script: &str) -> Launch {
        let (program, flag) = if cfg!(windows) {
            ("cmd.exe", "/C")
        } else {
            ("sh", "-c")
        };
        Launch::Program {
            program: program.into(),
            args: vec![flag.into(), script.into()],
        }
    }

    /// A harness that is really the shell, so a "conversation" can be started without an agent
    /// on the machine. Its prompt is the script to run.
    fn shell_harness() -> HarnessOverride {
        let (command, flag) = if cfg!(windows) {
            ("cmd.exe", "/C")
        } else {
            ("sh", "-c")
        };
        HarnessOverride {
            id: "sh-agent".into(),
            builtin: Some(false),
            command: Some(command.into()),
            prompt_args: Some(vec![flag.into(), "{prompt}".into()]),
            session_id_mode: Some(SessionIdMode::Assigned),
            ..Default::default()
        }
    }

    fn launcher<'a>(
        store: &'a Store,
        host: &'a dyn TerminalHost,
        env: &'a Arc<ShellEnv>,
        harnesses: &'a [HarnessOverride],
        activity: &'a ActivitySettings,
        data_dir: &'a Path,
    ) -> Launcher<'a> {
        Launcher {
            store,
            host,
            env,
            harnesses,
            instructions: &[],
            activity,
            launched_by: LaunchedBy::Cli,
            data_dir,
        }
    }

    /// A session `ys` starts says so, which is how a window open on the same daemon knows to
    /// show it; one the app starts does not, so the window is not told about its own tabs.
    #[test]
    fn a_session_ys_starts_is_labelled_for_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher::default();
        let env = process_env();
        let harnesses = [shell_harness()];
        let activity = ActivitySettings::default();
        let mut launcher = launcher(&store, &host, &env, &harnesses, &activity, dir.path());
        let start = |launcher: &Launcher<'_>| {
            launcher
                .in_workspace(
                    &ws,
                    Launch::Harness(HarnessRequest {
                        id: "sh-agent".into(),
                        model: None,
                        effort: None,
                        prompt: Some("exit 0".into()),
                        handoff: false,
                        skip_memory: true,
                        quiet_memory: true,
                        skip_context: true,
                        fork_packet: None,
                    }),
                    SIZE,
                )
                .unwrap()
        };

        let from_ys = start(&launcher);
        assert_eq!(from_ys.labels[LAUNCHED_BY_LABEL], "cli");
        assert_eq!(started_by_cli(&from_ys), Some(ws.as_str()));

        launcher.launched_by = LaunchedBy::App;
        let from_app = start(&launcher);
        assert_eq!(from_app.labels[LAUNCHED_BY_LABEL], "app");
        assert_eq!(started_by_cli(&from_app), None);
    }

    /// With the project sharing its memory, the agent's first message carries the approved
    /// entries after the user's words; the record keeps the user's words alone, so the task on
    /// record is unchanged. A handoff, an opt-out and a bare launch get nothing added.
    #[test]
    fn memory_goes_to_the_agent_after_the_message_and_never_into_the_record() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let project = store.workspace(&ws).unwrap().unwrap().project_id;
        crate::memory::write(&store, &project, "The tests need TZ=UTC.").unwrap();
        store.set_memory_shared(&project, true).unwrap();
        let host = PlanCatcher::default();
        let env = process_env();
        let harnesses = [shell_harness()];
        let activity = ActivitySettings::default();
        let launcher = launcher(&store, &host, &env, &harnesses, &activity, dir.path());
        let quiet = std::cell::Cell::new(false);
        let start = |prompt: Option<&str>, handoff: bool, skip_memory: bool| {
            launcher
                .in_workspace(
                    &ws,
                    Launch::Harness(HarnessRequest {
                        id: "sh-agent".into(),
                        model: None,
                        effort: None,
                        prompt: prompt.map(str::to_owned),
                        handoff,
                        skip_memory,
                        quiet_memory: quiet.get(),
                        skip_context: false,
                        fork_packet: None,
                    }),
                    SIZE,
                )
                .unwrap();
            host.plans.lock().unwrap().pop().unwrap().args.join(" ")
        };

        let sent = start(Some("exit 0"), false, false);
        assert!(sent.contains("exit 0\n\n## Project memory"), "{sent}");
        assert!(sent.contains("The tests need TZ=UTC."), "{sent}");
        assert_eq!(
            store.session_prompts(&ws).unwrap(),
            ["exit 0"],
            "the task on record is the user's words alone"
        );

        assert!(sent.contains("ys memory propose"), "{sent}");
        // A launch the user did not make by hand — a workflow's — gets the notes, not the
        // request to propose more.
        quiet.set(true);
        let sent = start(Some("exit 0"), false, false);
        assert!(sent.contains("The tests need TZ=UTC."), "{sent}");
        assert!(!sent.contains("ys memory propose"), "{sent}");
        quiet.set(false);

        assert!(
            !start(Some("exit 0"), true, false).contains("Project memory"),
            "handoff"
        );
        assert!(
            !start(Some("exit 0"), false, true).contains("Project memory"),
            "opted out"
        );
        assert!(
            !start(None, false, false).contains("Project memory"),
            "no first message"
        );
        store.set_memory_shared(&project, false).unwrap();
        assert!(
            !start(Some("exit 0"), false, false).contains("Project memory"),
            "not shared"
        );

        // With nothing approved, the user's own launch is asked to propose; a quiet one gets
        // nothing at all.
        store.set_memory_shared(&project, true).unwrap();
        for entry in crate::memory::approved(&store, &project).unwrap() {
            crate::memory::decide(&store, &entry.id, crate::memory::Decision::Revoke).unwrap();
        }
        assert!(start(Some("exit 0"), false, false).contains("Nothing is in it yet."));
        quiet.set(true);
        assert!(!start(Some("exit 0"), false, false).contains("Project memory"));
    }

    /// A new agent's first message carries the smoke-tests pointer when the worktree has a
    /// `.yardsort/tests` folder or the project has a test environment set — and not for a handoff,
    /// a fork, a message-less launch, or a project with neither.
    #[test]
    fn a_new_agent_is_told_about_the_projects_smoke_tests() {
        let host = PlanCatcher::default();
        let env = process_env();
        let harnesses = [shell_harness()];
        let activity = ActivitySettings::default();
        let start = |ws: &str,
                     store: &Store,
                     dir: &std::path::Path,
                     prompt: Option<&str>,
                     handoff: bool,
                     fork: Option<String>| {
            let launcher = launcher(store, &host, &env, &harnesses, &activity, dir);
            launcher
                .in_workspace(
                    ws,
                    Launch::Harness(HarnessRequest {
                        id: "sh-agent".into(),
                        model: None,
                        effort: None,
                        prompt: prompt.map(str::to_owned),
                        handoff,
                        skip_memory: false,
                        quiet_memory: false,
                        skip_context: false,
                        fork_packet: fork,
                    }),
                    SIZE,
                )
                .unwrap();
            host.plans.lock().unwrap().pop().unwrap().args.join(" ")
        };

        // A worktree with a tests folder: the pointer is there, after the user's words.
        let folder = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(folder.path(), &store);
        std::fs::create_dir_all(crate::smoke::dir(folder.path())).unwrap();
        std::fs::write(
            crate::smoke::dir(folder.path()).join("health.yaml"),
            crate::smoke::EXAMPLE,
        )
        .unwrap();
        let sent = start(&ws, &store, folder.path(), Some("exit 0"), false, None);
        assert!(
            sent.contains("exit 0\n\n"),
            "after the user's words: {sent}"
        );
        assert!(sent.contains("## Smoke tests"), "{sent}");
        assert!(sent.contains("ys test list"), "{sent}");
        assert_eq!(
            store.session_prompts(&ws).unwrap(),
            ["exit 0"],
            "the task on record is the user's words alone"
        );
        // Not for a handoff, a fork, or a launch with no first message.
        assert!(
            !start(&ws, &store, folder.path(), Some("exit 0"), true, None).contains("Smoke tests")
        );
        assert!(!start(
            &ws,
            &store,
            folder.path(),
            Some("exit 0"),
            false,
            Some("packet".into())
        )
        .contains("Smoke tests"));
        assert!(!start(&ws, &store, folder.path(), None, false, None).contains("Smoke tests"));

        // A worktree with no folder but a test environment set: the pointer is there too.
        let bare = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(bare.path(), &store);
        let project = store.workspace(&ws).unwrap().unwrap().project_id;
        assert!(
            !start(&ws, &store, bare.path(), Some("exit 0"), false, None).contains("Smoke tests"),
            "nothing set yet"
        );
        store
            .set_project_test_env(&project, &[("TOKEN".to_owned(), "secret".to_owned())])
            .unwrap();
        assert!(
            start(&ws, &store, bare.path(), Some("exit 0"), false, None).contains("## Smoke tests")
        );

        // A project checkout holding another repository: the agent hears of `ys pr track`, after
        // the smoke tests, and again not for a handoff.
        std::fs::create_dir_all(bare.path().join("lib").join(".git")).unwrap();
        let sent = start(&ws, &store, bare.path(), Some("exit 0"), false, None);
        let smoke = sent.find("## Smoke tests").unwrap();
        let elsewhere = sent.find("## Other repositories").expect(&sent);
        assert!(smoke < elsewhere, "{sent}");
        assert!(
            sent.contains(&format!("`{}`", bare.path().join("lib").display())),
            "{sent}"
        );
        assert!(sent.contains("ys pr track"), "{sent}");
        assert!(!start(&ws, &store, bare.path(), Some("exit 0"), true, None)
            .contains("Other repositories"));
    }

    /// A new agent is told about `ys workspace done` when, and only when, a trigger in its
    /// workspace listens for it.
    #[test]
    fn a_new_agent_is_told_about_the_done_signal_when_a_trigger_listens_for_it() {
        let host = PlanCatcher::default();
        let env = process_env();
        let harnesses = [shell_harness()];
        let activity = ActivitySettings::default();
        let folder = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(folder.path(), &store);
        let start = |prompt: Option<&str>| {
            let launcher = launcher(&store, &host, &env, &harnesses, &activity, folder.path());
            launcher
                .in_workspace(
                    &ws,
                    Launch::Harness(HarnessRequest {
                        id: "sh-agent".into(),
                        model: None,
                        effort: None,
                        prompt: prompt.map(str::to_owned),
                        handoff: false,
                        skip_memory: false,
                        quiet_memory: false,
                        skip_context: false,
                        fork_packet: None,
                    }),
                    SIZE,
                )
                .unwrap();
            host.plans.lock().unwrap().pop().unwrap().args.join(" ")
        };
        assert!(!start(Some("exit 0")).contains("ys workspace done"));
        let workspace = store.workspace(&ws).unwrap().unwrap();
        store
            .add_trigger(
                &crate::store::TriggerFields {
                    name: "Review",
                    preset: None,
                    project_id: &workspace.project_id,
                    workspace_id: &ws,
                    workspace_name: &workspace.name,
                    session_id: None,
                    events: r#"["workspace.done"]"#,
                    filters: "{}",
                    target_kind: "workflow",
                    target_id: "code-review",
                    inputs: "{}",
                    quiet_ms: 0,
                    cap: 3,
                    notify: "failure",
                },
                "cli",
                0,
            )
            .unwrap();
        let sent = start(Some("exit 0"));
        assert!(sent.contains("## When you are done"), "{sent}");
        assert!(sent.contains("ys workspace done"), "{sent}");
        assert!(
            !start(None).contains("ys workspace done"),
            "not without a first message"
        );
    }

    /// A fork's packet goes to the agent after the user's message, in place of the memory it
    /// already carries; the record keeps the message alone, so it is the new workspace's task.
    /// With no message, the packet is still sent.
    #[test]
    fn a_fork_packet_goes_to_the_agent_after_the_message_in_place_of_memory() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let project = store.workspace(&ws).unwrap().unwrap().project_id;
        crate::memory::write(&store, &project, "The tests need TZ=UTC.").unwrap();
        store.set_memory_shared(&project, true).unwrap();
        let host = PlanCatcher::default();
        let env = process_env();
        let harnesses = [shell_harness()];
        let activity = ActivitySettings::default();
        let launcher = launcher(&store, &host, &env, &harnesses, &activity, dir.path());
        let start = |prompt: Option<&str>| {
            launcher
                .in_workspace(
                    &ws,
                    Launch::Harness(HarnessRequest {
                        id: "sh-agent".into(),
                        model: None,
                        effort: None,
                        prompt: prompt.map(str::to_owned),
                        handoff: false,
                        skip_memory: false,
                        quiet_memory: false,
                        skip_context: false,
                        fork_packet: Some("# Forked from Yardsort".into()),
                    }),
                    SIZE,
                )
                .unwrap();
            host.plans.lock().unwrap().pop().unwrap().args.join(" ")
        };

        let sent = start(Some("exit 0"));
        assert!(sent.contains("exit 0\n\n# Forked from Yardsort"), "{sent}");
        assert!(!sent.contains("Project memory"), "{sent}");
        assert_eq!(store.session_prompts(&ws).unwrap(), ["exit 0"]);

        let sent = start(None);
        assert!(sent.contains("# Forked from Yardsort"), "{sent}");
    }

    /// Beside another conversation, in a project that shares them, a new agent is told it can
    /// read them: as background context where its harness takes some, leaving the message as
    /// typed; after the message where it does not; not at all with neither, when opted out, or
    /// when the project does not share them. The record keeps the user's words alone.
    #[test]
    fn a_new_agent_is_told_about_the_other_conversations_where_its_harness_takes_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let project = store.workspace(&ws).unwrap().unwrap().project_id;
        // Claude has had a two-turn conversation here.
        let claude = dir.path().join("claude");
        let folder = claude.join("projects").join("-here");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("fixtures/claude-transcript/2.1.302/conversation.jsonl"),
            folder.join("claude-a.jsonl"),
        )
        .unwrap();
        store
            .add_session(&crate::store::NewSession {
                id: "rec-claude",
                workspace_id: &ws,
                harness_id: "claude",
                harness_session_id: Some("claude-a"),
                title: "notes",
                pty_session_id: "pty-claude",
                ..Default::default()
            })
            .unwrap();
        store.end_session_by_pty("pty-claude", Some(0)).unwrap();
        let mut vars = process_env().vars.clone();
        vars.insert("CLAUDE_CONFIG_DIR".into(), claude.to_string_lossy().into());
        let env = Arc::new(ShellEnv {
            vars,
            source: EnvSource::Process,
            warning: None,
        });
        let host = PlanCatcher::default();
        let mut with_context = shell_harness();
        with_context.id = "sh-context".into();
        with_context.context_args = Some(vec!["--context".into(), "{context}".into()]);
        let harnesses = [shell_harness(), with_context];
        let activity = ActivitySettings::default();
        let launcher = launcher(&store, &host, &env, &harnesses, &activity, dir.path());
        let start = |id: &str, prompt: Option<&str>, skip_context: bool| {
            launcher
                .in_workspace(
                    &ws,
                    Launch::Harness(HarnessRequest {
                        id: id.into(),
                        model: None,
                        effort: None,
                        prompt: prompt.map(str::to_owned),
                        handoff: false,
                        skip_memory: false,
                        quiet_memory: false,
                        skip_context,
                        fork_packet: None,
                    }),
                    SIZE,
                )
                .unwrap();
            host.plans.lock().unwrap().pop().unwrap()
        };
        let told = |plan: &LaunchPlan| plan.labels.get(CONTEXT_LABEL).cloned();
        store.set_conversations_shared(&project, true).unwrap();
        // Memory is its own section, tested above; out of the way here.
        store.set_memory_shared(&project, false).unwrap();

        // From the tab bar: no first message, so no turn; the note as background context.
        let plan = start("sh-context", None, false);
        let at = plan.args.iter().position(|a| a == "--context").unwrap();
        let note = &plan.args[at + 1];
        assert!(
            note.starts_with("Other agents have worked in this workspace: claude (2 turns, last "),
            "{note}"
        );
        assert!(note.contains("run `ys workspace context`"), "{note}");
        assert!(plan.prompt.is_none(), "nothing is typed in");
        assert_eq!(told(&plan).as_deref(), Some("claude's conversation"));

        // With a message, it is left as typed.
        let plan = start("sh-context", Some("exit 0"), false);
        assert_eq!(plan.args.last().map(String::as_str), Some("exit 0"));
        assert!(plan.args.iter().any(|a| a == "--context"));

        // A harness that takes no background context gets it after the message …
        let plan = start("sh-agent", Some("exit 0"), false);
        let sent = plan.args.last().unwrap();
        assert!(
            sent.starts_with("exit 0\n\n## This workspace's other conversations\n\nOther agents"),
            "{sent}"
        );
        assert_eq!(told(&plan).as_deref(), Some("claude's conversation"));
        assert_eq!(
            store
                .session_prompts(&ws)
                .unwrap()
                .last()
                .map(String::as_str),
            Some("exit 0"),
            "the task on record is the user's words alone"
        );
        // … and, with no message, nowhere to put it.
        let plan = start("sh-agent", None, false);
        assert!(!plan.args.join(" ").contains("Other agents"));
        assert_eq!(told(&plan), None);

        // Alt-click, or the composer's box.
        let plan = start("sh-context", Some("exit 0"), true);
        assert!(!plan.args.iter().any(|a| a == "--context"));
        assert_eq!(told(&plan), None);
        let plan = start("sh-agent", Some("exit 0"), true);
        assert!(!plan.args.join(" ").contains("Other agents"));

        // The project's switch.
        store.set_conversations_shared(&project, false).unwrap();
        let plan = start("sh-context", None, false);
        assert!(!plan.args.iter().any(|a| a == "--context"));
        assert_eq!(told(&plan), None);
    }

    /// The user's standing instructions go to every new agent: as background context where its
    /// harness takes some, ahead of the note about the other conversations; after the message
    /// where it does not, and nowhere when it has no message either. One meant for another
    /// harness is left out, and the record keeps the user's words alone.
    #[test]
    fn a_new_agent_is_given_the_standing_instructions() {
        use crate::instructions::{save, StandingInstruction};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher::default();
        let env = process_env();
        let mut with_context = shell_harness();
        with_context.id = "sh-context".into();
        with_context.context_args = Some(vec!["--context".into(), "{context}".into()]);
        let harnesses = [shell_harness(), with_context];
        let activity = ActivitySettings::default();
        let mut overrides = vec![];
        let mut sync = crate::instructions::builtin()
            .into_iter()
            .find(|i| i.id == "sync-first")
            .unwrap();
        sync.enabled = true;
        save(&mut overrides, &sync);
        save(
            &mut overrides,
            &StandingInstruction {
                id: String::new(),
                text: "Only for another agent.".into(),
                enabled: true,
                harnesses: vec!["codex".into()],
            },
        );
        let mut launcher = launcher(&store, &host, &env, &harnesses, &activity, dir.path());
        launcher.instructions = &overrides;
        let start = |launcher: &Launcher<'_>, id: &str, prompt: Option<&str>| {
            launcher
                .in_workspace(
                    &ws,
                    Launch::Harness(HarnessRequest {
                        id: id.into(),
                        model: None,
                        effort: None,
                        prompt: prompt.map(str::to_owned),
                        handoff: false,
                        skip_memory: true,
                        quiet_memory: false,
                        skip_context: false,
                        fork_packet: None,
                    }),
                    SIZE,
                )
                .unwrap();
            host.plans.lock().unwrap().pop().unwrap()
        };
        let context = |plan: &LaunchPlan| {
            plan.args
                .iter()
                .position(|a| a == "--context")
                .map(|at| plan.args[at + 1].clone())
        };

        // Background context, with or without a message; the message is left as typed.
        for prompt in [None, Some("exit 0")] {
            let plan = start(&launcher, "sh-context", prompt);
            let given = context(&plan).expect("the instructions as background context");
            assert!(given.starts_with("## Standing instructions\n"), "{given}");
            assert!(given.contains("- Before you start new work, run `git fetch`"));
            assert!(!given.contains("Only for another agent."));
            assert_eq!(
                plan.labels.get(CONTEXT_LABEL),
                None,
                "no conversation was told of"
            );
            if let Some(prompt) = prompt {
                assert_eq!(plan.args.last().map(String::as_str), Some(prompt));
            }
        }

        // After the message, for a harness with no background context …
        let plan = start(&launcher, "sh-agent", Some("exit 0"));
        let sent = plan.args.last().unwrap();
        assert!(
            sent.starts_with("exit 0\n\n## Standing instructions\n"),
            "{sent}"
        );
        assert_eq!(
            store
                .session_prompts(&ws)
                .unwrap()
                .last()
                .map(String::as_str),
            Some("exit 0"),
            "the task on record is the user's words alone"
        );
        // … and nowhere without one.
        let plan = start(&launcher, "sh-agent", None);
        assert!(!plan.args.join(" ").contains("Standing instructions"));
        let record = &plan.labels[RECORD_LABEL];
        assert!(!store.session_given_instructions(record).unwrap());

        // With none switched on, nothing is added.
        launcher.instructions = &[];
        let plan = start(&launcher, "sh-context", Some("exit 0"));
        assert_eq!(context(&plan), None);
        let plan = start(&launcher, "sh-agent", Some("exit 0"));
        assert!(!plan.args.join(" ").contains("Standing instructions"));
    }

    #[test]
    fn windows_budget_counts_expanded_context_and_quoting() {
        let claude = harness::find("claude", &[]).unwrap();
        let args = |context: String| {
            claude.start_args(&LaunchValues {
                prompt: Some("a".repeat(23_000)),
                context: Some(context),
                ..Default::default()
            })
        };
        assert!(fits_windows_command_line(&args("x".repeat(5_400))));
        assert!(!fits_windows_command_line(&args("🚀".repeat(5_400))));
        assert!(!fits_windows_command_line(&args("\"".repeat(5_400))));
    }

    /// A message short enough for the command line alone, but not with the background context
    /// beside it, is typed in instead, so the two together never pass the limit.
    #[test]
    fn a_message_that_fits_only_without_the_background_context_is_typed_in() {
        let mut with_context = shell_harness();
        with_context.id = "sh-context".into();
        with_context.context_args = Some(vec!["--context".into(), "{context}".into()]);
        let instructions = format!("## Standing instructions\n\n- {}\n", "x".repeat(6000));
        let launch = |prompt: String| {
            resolve_launch_with(
                Launch::Harness(HarnessRequest {
                    id: "sh-context".into(),
                    model: None,
                    effort: None,
                    prompt: Some(prompt),
                    handoff: false,
                    skip_memory: true,
                    quiet_memory: true,
                    skip_context: true,
                    fork_packet: None,
                }),
                std::slice::from_ref(&with_context),
                &Extras {
                    instructions: Some(&instructions),
                    ..Extras::default()
                },
            )
            .unwrap()
        };
        let fits = launch("y".repeat(MAX_ARGV_PROMPT - instructions.len() - 10));
        assert!(fits.paste_when_ready.is_none());
        let typed = launch("y".repeat(MAX_ARGV_PROMPT - 10));
        assert!(typed.paste_when_ready.is_some(), "typed in");
        assert!(
            typed.args.iter().any(|a| a == &instructions),
            "context stays"
        );
        assert!(typed.record.unwrap().given_instructions);
    }

    /// Instructions and the note about the other conversations share the one background context:
    /// the instructions first, the note after them.
    #[test]
    fn the_instructions_come_before_the_note_in_the_background_context() {
        let both = crate::instructions::background(
            Some("## Standing instructions\n\n- A\n"),
            Some("Other agents …"),
        )
        .unwrap();
        assert_eq!(both, "## Standing instructions\n\n- A\n\nOther agents …");
        assert_eq!(
            crate::instructions::background(None, Some("Other agents …")).as_deref(),
            Some("Other agents …")
        );
        assert_eq!(crate::instructions::background(None, None), None);
    }

    #[test]
    fn a_workspace_launch_is_a_recorded_run_and_tells_the_program_which_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher::default();
        let env = process_env();
        let harnesses = [shell_harness()];
        let activity = ActivitySettings::default();
        let launcher = launcher(&store, &host, &env, &harnesses, &activity, dir.path());

        let session = launcher
            .in_workspace(
                &ws,
                Launch::Harness(HarnessRequest {
                    id: "sh-agent".into(),
                    model: Some("m".into()),
                    effort: None,
                    prompt: Some("exit 0".into()),
                    handoff: false,
                    skip_memory: false,
                    quiet_memory: false,
                    skip_context: false,
                    fork_packet: None,
                }),
                SIZE,
            )
            .unwrap();
        let run_id = session.labels[RUN_LABEL].clone();
        let record_id = session.labels[RECORD_LABEL].clone();

        let plan = host.plans.lock().unwrap().remove(0);
        let var = |name: &str| {
            plan.env
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(var(activity::RUN_ENV), Some(run_id.clone()));
        assert_eq!(var(activity::WORKSPACE_ENV), Some(ws.clone()));
        assert_eq!(var(activity::RECORD_ENV), Some(record_id.clone()));
        // `Path` on Windows, `PATH` elsewhere: the point is that it is there exactly once.
        assert!(
            plan.env
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case("PATH"))
                .count()
                == 1,
            "appended to the user's environment, not replacing it"
        );

        let run = store.run(&run_id).unwrap().unwrap();
        assert_eq!(run.kind, "harness");
        assert_eq!(run.harness_id.as_deref(), Some("sh-agent"));
        assert_eq!(run.session_id.as_deref(), Some(record_id.as_str()));
        assert_eq!(run.pty_session_id.as_deref(), Some(session.id.0.as_str()));
        assert_eq!(run.launched_by, "cli");
        assert!(run.ended_at.is_none());
        let events = store.events(&ws, None, 10).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, "process.started");
        assert!(
            !events[0].payload.contains("exit 0"),
            "the prompt is never in an event: {}",
            events[0].payload
        );
        assert_eq!(events[0].session_id.as_deref(), Some(record_id.as_str()));
    }

    /// A shell or run command has no session record, so nothing called `settle_record` for it:
    /// a script that exited before the spawn returned stayed an open run until the next start
    /// called it interrupted. Every recorded launch is settled now.
    #[test]
    fn a_launch_that_has_already_ended_when_the_spawn_returns_is_settled_whatever_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher {
            exited: Some(pty_host::ExitInfo {
                code: 9,
                success: false,
                signal: None,
            }),
            ..Default::default()
        };
        let env = process_env();
        let activity = ActivitySettings::default();
        let launcher = launcher(&store, &host, &env, &[], &activity, dir.path());

        launcher.in_workspace(&ws, Launch::Shell, SIZE).unwrap();
        let run = &store.runs(&ws).unwrap()[0];
        assert_eq!(run.kind, "shell");
        assert_eq!(
            (run.exit_code, run.end_reason.as_deref()),
            (Some(9), Some("exited"))
        );
        let kinds: Vec<_> = store
            .events(&ws, None, 10)
            .unwrap()
            .into_iter()
            .map(|e| (e.kind, e.payload.contains("\"via\":\"settle\"")))
            .collect();
        assert_eq!(
            kinds,
            [
                ("process.exited".to_owned(), true),
                ("process.started".to_owned(), false)
            ]
        );
        assert_eq!(
            activity::end_interrupted(&store, &[]),
            0,
            "nothing left to call interrupted"
        );
    }

    #[test]
    fn a_shell_and_a_run_command_are_runs_too_but_a_launch_outside_a_workspace_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher::default();
        let env = process_env();
        let activity = ActivitySettings::default();
        let launcher = launcher(&store, &host, &env, &[], &activity, dir.path());

        launcher.in_workspace(&ws, Launch::Shell, SIZE).unwrap();
        launcher.in_workspace(&ws, script("exit 0"), SIZE).unwrap();
        let resolved = resolve_launch(script("exit 0"), &[]).unwrap();
        let outside = launcher.start(resolved, None, SIZE).unwrap();
        assert!(!outside.labels.contains_key(RUN_LABEL));

        let kinds: Vec<_> = store
            .runs(&ws)
            .unwrap()
            .into_iter()
            .map(|r| r.kind)
            .collect();
        assert_eq!(
            kinds,
            ["program", "shell"],
            "newest first, nothing for the outsider"
        );
        let plans = host.plans.lock().unwrap();
        assert!(plans[2].env.iter().all(|(k, _)| k != activity::RUN_ENV));
    }

    #[test]
    fn a_program_that_cannot_start_is_recorded_as_such_and_still_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher::default();
        let env = process_env();
        let activity = ActivitySettings::default();
        let launcher = launcher(&store, &host, &env, &[], &activity, dir.path());

        let error = launcher
            .in_workspace(
                &ws,
                Launch::Program {
                    program: "yardsort-no-such-program".into(),
                    args: vec![],
                },
                SIZE,
            )
            .unwrap_err();
        assert_eq!(error.code, "program_not_found");
        let run = &store.runs(&ws).unwrap()[0];
        assert_eq!(run.end_reason.as_deref(), Some("spawn_failed"));
        assert!(run.pty_session_id.is_none());
        let events = store.events(&ws, None, 10).unwrap();
        assert_eq!(events[0].kind, "process.spawn_failed");
        assert!(events[0].payload.contains("not found"));
    }

    #[test]
    fn recording_off_means_no_run_no_label_and_no_variable() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher::default();
        let env = process_env();
        let activity = ActivitySettings {
            record_lifecycle: false,
            ..Default::default()
        };
        let launcher = launcher(&store, &host, &env, &[], &activity, dir.path());
        let session = launcher.in_workspace(&ws, Launch::Shell, SIZE).unwrap();
        assert!(!session.labels.contains_key(RUN_LABEL));
        assert!(store.runs(&ws).unwrap().is_empty());
        let plan = host.plans.lock().unwrap().remove(0);
        assert!(plan.env.iter().all(|(k, _)| k != activity::RUN_ENV));
        assert!(
            plan.env.iter().any(|(k, _)| k == activity::WORKSPACE_ENV),
            "the workspace id is a fact of the launch, not of recording"
        );
    }

    /// Real processes in real PTYs from here: the exit path is where the platforms differ.
    fn real_host() -> (
        Arc<pty_host::PtyHost>,
        std::sync::mpsc::Receiver<pty_host::HostEvent>,
    ) {
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let host = pty_host::PtyHost::new(Arc::new(move |event| {
            let _ = tx.lock().unwrap().send(event);
        }));
        (Arc::new(host), rx)
    }

    /// The exits of every session in `ids`, however they are ordered: two processes started
    /// together end in whichever order the platform pleases, and an exit that arrives while
    /// another is being waited for must not be thrown away.
    fn wait_for_exits(
        events: &std::sync::mpsc::Receiver<pty_host::HostEvent>,
        ids: &[&pty_host::SessionId],
    ) -> std::collections::HashMap<pty_host::SessionId, pty_host::ExitInfo> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut seen = std::collections::HashMap::new();
        while seen.len() < ids.len() {
            match events.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            {
                Ok(pty_host::HostEvent::Exited { id, exit }) if ids.contains(&&id) => {
                    seen.insert(id, exit);
                }
                Ok(_) => {}
                Err(_) => panic!("no exit for {ids:?}"),
            }
        }
        seen
    }

    fn wait_for_exit(
        events: &std::sync::mpsc::Receiver<pty_host::HostEvent>,
        id: &pty_host::SessionId,
    ) -> pty_host::ExitInfo {
        wait_for_exits(events, &[id]).remove(id).unwrap()
    }

    #[test]
    fn a_process_that_exits_at_once_is_settled_in_the_record_and_the_run() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let (host, events) = real_host();
        let env = process_env();
        let harnesses = [shell_harness()];
        let activity = ActivitySettings::default();
        let launcher = launcher(
            &store,
            host.as_ref(),
            &env,
            &harnesses,
            &activity,
            dir.path(),
        );

        let session = launcher
            .in_workspace(
                &ws,
                Launch::Harness(HarnessRequest {
                    id: "sh-agent".into(),
                    model: None,
                    effort: None,
                    prompt: Some("exit 3".into()),
                    handoff: false,
                    skip_memory: false,
                    quiet_memory: false,
                    skip_context: false,
                    fork_packet: None,
                }),
                SIZE,
            )
            .unwrap();
        let exit = wait_for_exit(&events, &session.id);
        assert_eq!(exit.code, 3);
        // What the app's event sink and the CLI both do on an exit, whichever arrives first.
        let _ = store.end_session_by_pty(&session.id.0, Some(3));
        activity::record_exit(
            &store,
            &session.id.0,
            &activity::ExitFacts::from(&exit),
            activity::Via::Live,
        );
        // `in_workspace` settled it too, if the exit beat the record; the two must agree.
        launcher.settle_record(&session);

        let record = store
            .session(&session.labels[RECORD_LABEL])
            .unwrap()
            .unwrap();
        assert_eq!((record.running, record.exit_code), (false, Some(3)));
        let run = store.run(&session.labels[RUN_LABEL]).unwrap().unwrap();
        assert_eq!(
            (run.exit_code, run.end_reason.as_deref()),
            (Some(3), Some("exited"))
        );
        let kinds: Vec<_> = store
            .events(&ws, None, 10)
            .unwrap()
            .into_iter()
            .map(|e| e.kind)
            .collect();
        assert_eq!(kinds, ["process.exited", "process.started"], "once each");
    }

    #[test]
    fn two_workspaces_keep_their_runs_and_exits_apart() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let store = Store::in_memory();
        let (ws_a, ws_b) = (
            workspace_in(a.path(), &store),
            workspace_in(b.path(), &store),
        );
        let (host, events) = real_host();
        let env = process_env();
        let activity = ActivitySettings::default();
        let launcher = launcher(&store, host.as_ref(), &env, &[], &activity, a.path());

        let in_a = launcher
            .in_workspace(&ws_a, script("exit 1"), SIZE)
            .unwrap();
        let in_b = launcher
            .in_workspace(&ws_b, script("exit 2"), SIZE)
            .unwrap();
        for (id, exit) in wait_for_exits(&events, &[&in_a.id, &in_b.id]) {
            activity::record_exit(
                &store,
                &id.0,
                &activity::ExitFacts::from(&exit),
                activity::Via::Live,
            );
        }
        let code = |ws: &str| store.runs(ws).unwrap()[0].exit_code;
        assert_eq!((code(&ws_a), code(&ws_b)), (Some(1), Some(2)));
        assert_eq!(store.events(&ws_a, None, 10).unwrap().len(), 2);
        assert_eq!(store.events(&ws_b, None, 10).unwrap().len(), 2);
        assert_eq!(
            store.runs(&ws_a).unwrap()[0].pty_session_id.as_deref(),
            Some(in_a.id.0.as_str())
        );
    }

    /// The point of the recorder: a database that cannot take the row must not take the launch
    /// down with it.
    #[test]
    fn a_broken_activity_table_does_not_stop_a_launch() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        store.break_activity_tables();
        let (host, events) = real_host();
        let env = process_env();
        let harnesses = [shell_harness()];
        let activity = ActivitySettings::default();
        let launcher = launcher(
            &store,
            host.as_ref(),
            &env,
            &harnesses,
            &activity,
            dir.path(),
        );

        let session = launcher
            .in_workspace(
                &ws,
                Launch::Harness(HarnessRequest {
                    id: "sh-agent".into(),
                    model: None,
                    effort: None,
                    prompt: Some("exit 0".into()),
                    handoff: false,
                    skip_memory: false,
                    quiet_memory: false,
                    skip_context: false,
                    fork_packet: None,
                }),
                SIZE,
            )
            .expect("the launch goes ahead");
        assert!(!session.labels.contains_key(RUN_LABEL));
        wait_for_exit(&events, &session.id);
        launcher.settle_record(&session);
        assert!(
            store
                .session(&session.labels[RECORD_LABEL])
                .unwrap()
                .is_some(),
            "the record is written as before"
        );
        let failed = store
            .diagnostics()
            .unwrap()
            .into_iter()
            .find(|d| d.name == "write_failed")
            .expect("the failure is counted, not raised");
        assert!(failed.count >= 1);
    }

    #[cfg(not(windows))]
    #[test]
    fn programs_run_directly_off_windows() {
        let (program, args) = wrap_for_platform("/usr/bin/tool.cmd".into(), vec!["a".into()]);
        assert_eq!(
            (program.as_str(), args),
            ("/usr/bin/tool.cmd", vec!["a".to_owned()])
        );
    }

    #[test]
    fn a_claude_launch_is_given_hooks_when_asked_and_only_then() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher::default();
        let env = process_env();
        // "Claude Code" is whatever the built-in is overridden to run; here, the shell.
        let (command, flag) = if cfg!(windows) {
            ("cmd.exe", "/C")
        } else {
            ("sh", "-c")
        };
        let claude = |base_args: Vec<&str>| HarnessOverride {
            id: "claude".into(),
            command: Some(command.into()),
            base_args: Some(base_args.into_iter().map(String::from).collect()),
            session_args: Some(vec![]),
            prompt_args: Some(vec![flag.into(), "{prompt}".into()]),
            ..Default::default()
        };
        let request = || {
            Launch::Harness(HarnessRequest {
                id: "claude".into(),
                model: None,
                effort: None,
                prompt: Some("exit 0".into()),
                handoff: false,
                skip_memory: false,
                quiet_memory: false,
                skip_context: false,
                fork_packet: None,
            })
        };
        let on = ActivitySettings {
            capture_claude: true,
            ..Default::default()
        };

        let harnesses = [claude(vec![])];
        let armed = launcher(&store, &host, &env, &harnesses, &on, dir.path());
        let session = armed.in_workspace(&ws, request(), SIZE).unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        let at = plan
            .args
            .iter()
            .position(|arg| arg == "--settings")
            .expect("--settings added");
        let settings = PathBuf::from(&plan.args[at + 1]);
        assert_eq!(settings, activity::claude::settings_path(dir.path()));
        let written: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
        assert_eq!(
            written["hooks"]["PreToolUse"][0]["hooks"][0]["args"],
            serde_json::json!([
                activity::hook::HOOK_FLAG,
                "claude",
                activity::inbox_dir(dir.path()).to_string_lossy()
            ])
        );
        let started = store
            .all_events(Some(&ws))
            .unwrap()
            .into_iter()
            .find(|event| event.kind == "process.started")
            .unwrap();
        assert_eq!(
            started.run_id.as_deref(),
            Some(session.labels[RUN_LABEL].as_str())
        );
        assert!(
            started.payload.contains(r#""capture":"hook""#),
            "{}",
            started.payload
        );

        // The switch off: the same launch, untouched.
        let off = ActivitySettings::default();
        let plain = launcher(&store, &host, &env, &harnesses, &off, dir.path());
        plain.in_workspace(&ws, request(), SIZE).unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        assert!(!plan.args.iter().any(|arg| arg == "--settings"));

        // Another harness is never touched, whatever the switch says.
        let others = [shell_harness()];
        let other = launcher(&store, &host, &env, &others, &on, dir.path());
        other
            .in_workspace(
                &ws,
                Launch::Harness(HarnessRequest {
                    id: "sh-agent".into(),
                    model: None,
                    effort: None,
                    prompt: Some("exit 0".into()),
                    handoff: false,
                    skip_memory: false,
                    quiet_memory: false,
                    skip_context: false,
                    fork_packet: None,
                }),
                SIZE,
            )
            .unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        assert!(!plan.args.iter().any(|arg| arg == "--settings"));

        // The user's own `--settings` wins, and the refusal is counted, not fatal.
        let theirs = [claude(vec!["--settings", "mine.json"])];
        let overridden = launcher(&store, &host, &env, &theirs, &on, dir.path());
        overridden.in_workspace(&ws, request(), SIZE).unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        assert_eq!(
            plan.args.iter().filter(|arg| *arg == "--settings").count(),
            1
        );
        assert!(store
            .diagnostics()
            .unwrap()
            .iter()
            .any(|d| d.name == "hooks_not_armed"));
    }

    #[test]
    fn a_codex_launch_is_given_notify_when_asked_and_only_then() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher::default();
        let env = process_env();
        let (command, flag) = if cfg!(windows) {
            ("cmd.exe", "/C")
        } else {
            ("sh", "-c")
        };
        let harnesses = [HarnessOverride {
            id: "codex".into(),
            command: Some(command.into()),
            prompt_args: Some(vec![flag.into(), "{prompt}".into()]),
            ..Default::default()
        }];
        let request = || {
            Launch::Harness(HarnessRequest {
                id: "codex".into(),
                model: None,
                effort: Some("high".into()),
                prompt: Some("exit 0".into()),
                handoff: false,
                skip_memory: false,
                quiet_memory: false,
                skip_context: false,
                fork_packet: None,
            })
        };
        let on = ActivitySettings {
            capture_codex: true,
            ..Default::default()
        };
        let armed = launcher(&store, &host, &env, &harnesses, &on, dir.path());
        armed.in_workspace(&ws, request(), SIZE).unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        let notify = plan
            .args
            .iter()
            .find(|arg| arg.starts_with("notify="))
            .expect("a notify override");
        let value: toml::Value = toml::from_str(notify).unwrap();
        let argv = value["notify"].as_array().unwrap();
        assert_eq!(argv[1].as_str(), Some(activity::hook::HOOK_FLAG));
        assert_eq!(argv[2].as_str(), Some("codex"));
        assert_eq!(
            argv[3].as_str(),
            Some(activity::inbox_dir(dir.path()).to_string_lossy().as_ref())
        );
        let at = plan.args.iter().position(|a| a == notify).unwrap();
        assert_eq!(plan.args[at - 1], "-c");
        assert!(
            plan.args
                .contains(&"model_reasoning_effort=\"high\"".to_owned()),
            "the effort override is still there: {:?}",
            plan.args
        );
        let started = store
            .all_events(Some(&ws))
            .unwrap()
            .into_iter()
            .find(|event| event.kind == "process.started")
            .unwrap();
        assert!(
            started.payload.contains(r#""capture":"notify""#),
            "{}",
            started.payload
        );

        // Only Codex, and only when asked.
        let claude_only = ActivitySettings {
            capture_claude: true,
            ..Default::default()
        };
        let plain = launcher(&store, &host, &env, &harnesses, &claude_only, dir.path());
        plain.in_workspace(&ws, request(), SIZE).unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        assert!(!plan.args.iter().any(|arg| arg.starts_with("notify=")));
    }

    #[test]
    fn an_opencode_launch_is_given_its_plugin_through_the_environment_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher::default();
        let env = process_env();
        let (command, flag) = if cfg!(windows) {
            ("cmd.exe", "/C")
        } else {
            ("sh", "-c")
        };
        let opencode = |base_args: Vec<&str>| HarnessOverride {
            id: "opencode".into(),
            command: Some(command.into()),
            base_args: Some(base_args.into_iter().map(String::from).collect()),
            prompt_args: Some(vec![flag.into(), "{prompt}".into()]),
            ..Default::default()
        };
        let request = || {
            Launch::Harness(HarnessRequest {
                id: "opencode".into(),
                model: None,
                effort: None,
                prompt: Some("exit 0".into()),
                handoff: false,
                skip_memory: false,
                quiet_memory: false,
                skip_context: false,
                fork_packet: None,
            })
        };
        let on = ActivitySettings {
            capture_opencode: true,
            ..Default::default()
        };
        let harnesses = [opencode(vec![])];
        let armed = launcher(&store, &host, &env, &harnesses, &on, dir.path());
        armed.in_workspace(&ws, request(), SIZE).unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        let (_, content) = plan
            .env
            .iter()
            .find(|(k, _)| k == activity::opencode::CONFIG_ENV)
            .expect("the configuration variable");
        let config: serde_json::Value = serde_json::from_str(content).unwrap();
        assert_eq!(
            config["plugin"][0],
            activity::opencode::file_url(&activity::opencode::plugin_path(dir.path()))
        );
        assert!(activity::opencode::plugin_path(dir.path()).is_file());
        assert!(
            !plan.args.iter().any(|a| a.contains("plugin")),
            "nothing on the command line: {:?}",
            plan.args
        );
        let started = store
            .all_events(Some(&ws))
            .unwrap()
            .into_iter()
            .find(|event| event.kind == "process.started")
            .unwrap();
        assert!(
            started.payload.contains(r#""capture":"plugin""#),
            "{}",
            started.payload
        );

        // Off, or `--pure`: nothing given.
        let off = ActivitySettings::default();
        let plain = launcher(&store, &host, &env, &harnesses, &off, dir.path());
        plain.in_workspace(&ws, request(), SIZE).unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        assert!(!plan
            .env
            .iter()
            .any(|(k, _)| k == activity::opencode::CONFIG_ENV));
        let pure = [opencode(vec!["--pure"])];
        let refused = launcher(&store, &host, &env, &pure, &on, dir.path());
        refused.in_workspace(&ws, request(), SIZE).unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        assert!(!plan
            .env
            .iter()
            .any(|(k, _)| k == activity::opencode::CONFIG_ENV));
        assert!(store
            .diagnostics()
            .unwrap()
            .iter()
            .any(|d| d.name == "hooks_not_armed"));
    }

    /// An OpenCode that says it is 2 is given its plugin as a folder, and a server of its own:
    /// `--standalone`, before everything else on its command line.
    #[cfg(unix)]
    #[test]
    fn an_opencode_2_launch_is_given_its_plugin_and_a_server_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher::default();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let program = bin.join("opencode-two");
        crate::program::testing::executable(
            &program,
            "#!/bin/sh\n[ \"$1\" = --version ] && echo 'opencode v2.2.6'\nexit 0\n",
        );
        let mut vars: std::collections::BTreeMap<String, String> = std::env::vars().collect();
        let path = format!(
            "{}:{}",
            bin.display(),
            vars.get("PATH").cloned().unwrap_or_default()
        );
        vars.insert("PATH".into(), path);
        let env = Arc::new(ShellEnv {
            vars,
            source: EnvSource::Process,
            warning: None,
        });
        let harnesses = [HarnessOverride {
            id: "opencode".into(),
            command: Some("opencode-two".into()),
            ..Default::default()
        }];
        let on = ActivitySettings {
            capture_opencode: true,
            ..Default::default()
        };
        let request = Launch::Harness(HarnessRequest {
            id: "opencode".into(),
            model: None,
            effort: None,
            prompt: Some("hello".into()),
            handoff: false,
            skip_memory: false,
            quiet_memory: false,
            skip_context: false,
            fork_packet: None,
        });
        launcher(&store, &host, &env, &harnesses, &on, dir.path())
            .in_workspace(&ws, request, SIZE)
            .unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        assert_eq!(
            plan.args.first().map(String::as_str),
            Some("--standalone"),
            "{:?}",
            plan.args
        );
        assert_eq!(
            plan.args.get(1).map(String::as_str),
            Some("--prompt"),
            "{:?}",
            plan.args
        );
        let (_, content) = plan
            .env
            .iter()
            .find(|(k, _)| k == activity::opencode::CONFIG_ENV)
            .expect("the configuration variable");
        let config: serde_json::Value = serde_json::from_str(content).unwrap();
        assert_eq!(
            config["plugins"][0],
            activity::opencode::file_url(&activity::opencode::plugin_dir(dir.path()))
        );
    }

    #[test]
    fn a_grok_launch_is_marked_for_its_session_files_when_asked_and_given_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher::default();
        let env = process_env();
        let (command, flag) = if cfg!(windows) {
            ("cmd.exe", "/C")
        } else {
            ("sh", "-c")
        };
        let harnesses = [HarnessOverride {
            id: "grok".into(),
            command: Some(command.into()),
            prompt_args: Some(vec![flag.into(), "{prompt}".into()]),
            session_args: Some(vec![]),
            ..Default::default()
        }];
        let request = || {
            Launch::Harness(HarnessRequest {
                id: "grok".into(),
                model: None,
                effort: None,
                prompt: Some("exit 0".into()),
                handoff: false,
                // The command line is what is looked at here, not what goes after the message.
                skip_memory: true,
                quiet_memory: false,
                skip_context: false,
                fork_packet: None,
            })
        };
        let on = ActivitySettings {
            capture_grok: true,
            ..Default::default()
        };
        let marked = launcher(&store, &host, &env, &harnesses, &on, dir.path());
        let session = marked.in_workspace(&ws, request(), SIZE).unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        assert_eq!(
            plan.args,
            [flag, "exit 0"],
            "nothing added to the command line"
        );
        let run = store.run(&session.labels[RUN_LABEL]).unwrap().unwrap();
        assert!(
            run.harness_session_id.is_some(),
            "the id Yardsort chose, for finding the files"
        );
        let started = store
            .all_events(Some(&ws))
            .unwrap()
            .into_iter()
            .find(|event| event.kind == "process.started")
            .unwrap();
        assert!(
            started.payload.contains(r#""capture":"session_file""#),
            "{}",
            started.payload
        );

        let off = ActivitySettings::default();
        let plain = launcher(&store, &host, &env, &harnesses, &off, dir.path());
        plain.in_workspace(&ws, request(), SIZE).unwrap();
        let started = store
            .all_events(Some(&ws))
            .unwrap()
            .into_iter()
            .rfind(|event| event.kind == "process.started")
            .unwrap();
        assert!(
            started.payload.contains(r#""capture":null"#),
            "{}",
            started.payload
        );
    }

    #[test]
    fn a_pi_family_launch_is_given_its_extension_when_asked_and_only_for_the_one_asked() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher::default();
        let env = process_env();
        let (command, flag) = if cfg!(windows) {
            ("cmd.exe", "/C")
        } else {
            ("sh", "-c")
        };
        // The real definitions put the prompt after a `--`, and so must the extension not.
        let harness = |id: &str| HarnessOverride {
            id: id.into(),
            command: Some(command.into()),
            base_args: Some(vec![flag.into()]),
            prompt_args: Some(vec!["--".into(), "{prompt}".into()]),
            session_args: Some(vec![]),
            ..Default::default()
        };
        let harnesses = [harness("omp"), harness("pi")];
        let request = |id: &str| {
            Launch::Harness(HarnessRequest {
                id: id.into(),
                model: None,
                effort: None,
                prompt: Some("exit 0".into()),
                handoff: false,
                skip_memory: false,
                quiet_memory: false,
                skip_context: false,
                fork_packet: None,
            })
        };
        let omp_only = ActivitySettings {
            capture_omp: true,
            ..Default::default()
        };
        let launcher = launcher(&store, &host, &env, &harnesses, &omp_only, dir.path());
        launcher.in_workspace(&ws, request("omp"), SIZE).unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        let at = plan.args.iter().position(|a| a == "-e").expect("-e added");
        assert_eq!(
            plan.args[at + 1],
            activity::pi::extension_path(dir.path(), "omp").to_string_lossy()
        );
        assert!(
            at < plan.args.iter().position(|a| a == "--").unwrap(),
            "before the prompt: {:?}",
            plan.args
        );
        let started = store
            .all_events(Some(&ws))
            .unwrap()
            .into_iter()
            .rfind(|event| event.kind == "process.started")
            .unwrap();
        assert!(
            started.payload.contains(r#""capture":"extension""#),
            "{}",
            started.payload
        );

        // pi's switch is off: pi gets nothing, even though the adapter serves it.
        launcher.in_workspace(&ws, request("pi"), SIZE).unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        assert!(!plan.args.iter().any(|a| a == "-e"), "{:?}", plan.args);
    }

    #[test]
    fn a_cursor_launch_is_given_its_plugin_directory_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory();
        let ws = workspace_in(dir.path(), &store);
        let host = PlanCatcher::default();
        let env = process_env();
        let (command, flag) = if cfg!(windows) {
            ("cmd.exe", "/C")
        } else {
            ("sh", "-c")
        };
        let harnesses = [HarnessOverride {
            id: "cursor".into(),
            command: Some(command.into()),
            base_args: Some(vec![flag.into()]),
            prompt_args: Some(vec!["--".into(), "{prompt}".into()]),
            session_args: Some(vec![]),
            ..Default::default()
        }];
        let request = || {
            Launch::Harness(HarnessRequest {
                id: "cursor".into(),
                model: None,
                effort: None,
                prompt: Some("exit 0".into()),
                handoff: false,
                skip_memory: false,
                quiet_memory: false,
                skip_context: false,
                fork_packet: None,
            })
        };
        let off = ActivitySettings::default();
        let quiet = launcher(&store, &host, &env, &harnesses, &off, dir.path());
        quiet.in_workspace(&ws, request(), SIZE).unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        assert!(
            !plan.args.iter().any(|a| a == "--plugin-dir"),
            "{:?}",
            plan.args
        );

        let on = ActivitySettings {
            capture_cursor: true,
            ..Default::default()
        };
        let armed = launcher(&store, &host, &env, &harnesses, &on, dir.path());
        armed.in_workspace(&ws, request(), SIZE).unwrap();
        let plan = host.plans.lock().unwrap().remove(0);
        let at = plan
            .args
            .iter()
            .position(|a| a == "--plugin-dir")
            .expect("--plugin-dir added");
        assert_eq!(
            plan.args[at + 1],
            activity::cursor::plugin_dir(dir.path()).to_string_lossy()
        );
        assert!(
            at < plan.args.iter().position(|a| a == "--").unwrap(),
            "before the prompt: {:?}",
            plan.args
        );
        assert!(activity::cursor::plugin_dir(dir.path())
            .join("hooks/hooks.json")
            .is_file());
        let started = store
            .all_events(Some(&ws))
            .unwrap()
            .into_iter()
            .rfind(|event| event.kind == "process.started")
            .unwrap();
        assert!(
            started.payload.contains(r#""capture":"hook""#),
            "{}",
            started.payload
        );
    }
}
