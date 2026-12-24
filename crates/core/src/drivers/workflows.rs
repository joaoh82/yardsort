//! The workflows' thread. It wakes every second, and at once when a session goes quiet or ends,
//! and moves every queued and running run on. See [`driver`] for what a tick does. Runs are picked
//! up from the database whoever queued them: `ys workflow run` writes the row and nothing else.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use pty_host::{HostEvent, SessionInfo, TermSize};

use super::{git, smoke, Change, Home, Wake, Woken, TICK};
use crate::activity::LaunchedBy;
use crate::forge::Gh;
use crate::launch::{HarnessRequest, Launch, Launcher};
use crate::smoke::runner;
use crate::store::{Store, StoreResult};
use crate::usage::logs::Sources;
use crate::workflow::driver::{self, BranchPr, Conversation, Hands, OpenPr, PrAsk};

/// How long one transcript read may take before the step fails. The driver thread does not
/// wait this long: it peeks, and asks again on the next tick, reusing the same read.
const TRANSCRIPT_LIMIT: Duration = Duration::from_secs(20);

/// How long the first peek waits, so a short transcript finishes on the same tick.
const TRANSCRIPT_PEEK: Duration = Duration::from_millis(100);

/// The size an agent is started at. Its tab resizes it when a window shows it.
const SIZE: TermSize = TermSize {
    cols: 120,
    rows: 30,
};

pub struct Workflows {
    wake: Wake,
    driver: driver::Driver,
}

impl Workflows {
    pub(super) fn new(wake: Wake) -> Self {
        Self {
            wake,
            driver: driver::Driver::default(),
        }
    }

    /// Every host event passes through here. A quiet or an exit is a reason to look now.
    pub(super) fn observe(&self, event: &HostEvent) {
        if self.driver.observe(event) {
            self.wake();
        }
    }

    /// Issue a replacement code and remember it, so the next tick does not issue another.
    pub fn issue_approval_code(
        &self,
        store: &Store,
        run_id: &str,
        step_id: &str,
    ) -> StoreResult<Option<(String, bool)>> {
        self.driver
            .issue_approval_code(store, run_id, step_id, true)
    }

    /// Issue a replacement answer code and remember it, so the next tick does not issue another.
    pub fn issue_answer_code(
        &self,
        store: &Store,
        run_id: &str,
        step_id: &str,
    ) -> StoreResult<Option<(String, bool)>> {
        self.driver.issue_answer_code(store, run_id, step_id, true)
    }

    /// The one-time code a signed-in phone may submit. Not logged, and not written.
    pub fn code_for_phone(
        &self,
        store: &Store,
        run_id: &str,
        step_id: &str,
    ) -> StoreResult<Option<String>> {
        self.driver.code_for_phone(store, run_id, step_id)
    }

    /// Look at the runs now rather than at the next tick: one was just queued, say.
    pub fn wake(&self) {
        self.wake.wake();
    }
}

pub(super) fn drive(home: &Arc<dyn Home>, workflows: &Workflows, woken: &Woken) {
    let tests = runner::Driver::new();
    // The user's folder as last seen. A file changed outside the window — `ys workflow save`
    // from the Floor Manager, say — is shown without waiting for a run to move.
    let mut folder = None;
    while woken.wait(TICK) {
        let stamp = crate::workflow::folder_stamp(home.data_dir());
        if folder.as_ref().is_some_and(|seen| *seen != stamp) {
            home.changed(Change::WorkflowFiles);
        }
        folder = Some(stamp);
        // Git answers what a workspace row does not know: the branch of the project's own
        // checkout. Without git nothing here could have started anyway.
        let Some(git) = git(&**home, "workflows") else {
            continue;
        };
        match workflows
            .driver
            .tick(home.store(), home.terminals(), &HomeHands(home), &git)
        {
            Ok(true) => home.changed(Change::WorkflowRuns),
            Ok(false) => {}
            Err(error) => eprintln!("workflows: cannot read runs: {}", error.message),
        }
        smoke::tick(&**home, &tests);
    }
}

struct TranscriptJob {
    started: Instant,
    rx: Receiver<Result<Option<String>, String>>,
}

/// One read belongs to one step of one run. A later step does not pick up an earlier result.
type TranscriptKey = (String, String, String, bool);

fn transcript_jobs() -> &'static Mutex<HashMap<TranscriptKey, TranscriptJob>> {
    static JOBS: OnceLock<Mutex<HashMap<TranscriptKey, TranscriptJob>>> = OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn approval_codes() -> &'static Mutex<HashMap<(String, String), String>> {
    static CODES: OnceLock<Mutex<HashMap<(String, String), String>>> = OnceLock::new();
    CODES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Keep a one-time code this process issued, for whoever asks to be shown it. In memory only.
pub fn remember_approval_code(run_id: &str, step_id: &str, code: &str) {
    approval_codes()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert((run_id.to_owned(), step_id.to_owned()), code.to_owned());
}

/// The one-time code of a waiting step, when this process issued it.
pub fn approval_code_for(run_id: &str, step_id: &str) -> Option<String> {
    approval_codes()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&(run_id.to_owned(), step_id.to_owned()))
        .cloned()
}

/// Peek at the read for this step. The first call starts one thread. Later calls reuse it.
/// A job older than [`TRANSCRIPT_LIMIT`] is dropped and the step fails. A new thread is not
/// started in its place, or the step would wait forever. Finished jobs of other steps stay
/// out of this key.
fn poll_transcript(
    home: &Arc<dyn Home>,
    run_id: &str,
    step_id: &str,
    workspace_id: &str,
    record: &str,
    raw: bool,
) -> Result<Conversation, String> {
    let key = (
        run_id.to_owned(),
        step_id.to_owned(),
        record.to_owned(),
        raw,
    );
    let mut jobs = transcript_jobs()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let stale: Vec<TranscriptKey> = jobs
        .iter()
        .filter(|(_, job)| job.started.elapsed() >= TRANSCRIPT_LIMIT)
        .map(|(key, _)| key.clone())
        .collect();
    let this_was_stale = stale.iter().any(|old| old == &key);
    for old in stale {
        jobs.remove(&old);
    }
    if this_was_stale {
        return Err("Reading that conversation took too long, so it was not copied.".into());
    }
    if !jobs.contains_key(&key) {
        let (tx, rx) = mpsc::channel();
        let home = Arc::clone(home);
        let workspace_id = workspace_id.to_owned();
        let record = record.to_owned();
        let spawned = std::thread::Builder::new()
            .name("artifact-transcript".into())
            .spawn(move || {
                let result = read_transcript(&*home, &workspace_id, &record, raw)
                    .map(|text| text.map(|text| crate::workflow::artifact::cap(&text).0));
                let _ = tx.send(result);
            });
        if let Err(error) = spawned {
            return Err(format!(
                "Could not read that session's conversation: {error}"
            ));
        }
        jobs.insert(
            key.clone(),
            TranscriptJob {
                started: Instant::now(),
                rx,
            },
        );
    }
    let job = jobs.remove(&key).expect("the job was just inserted");
    let started = job.started;
    drop(jobs);
    let wait = TRANSCRIPT_PEEK.saturating_sub(started.elapsed());
    match job.rx.recv_timeout(wait) {
        Ok(_) if started.elapsed() >= TRANSCRIPT_LIMIT => {
            Err("Reading that conversation took too long, so it was not copied.".into())
        }
        Ok(result) => result.map(Conversation::Ready),
        Err(RecvTimeoutError::Timeout) if started.elapsed() >= TRANSCRIPT_LIMIT => {
            Err("Reading that conversation took too long, so it was not copied.".into())
        }
        Err(RecvTimeoutError::Timeout) => {
            transcript_jobs()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key, job);
            Ok(Conversation::Later)
        }
        Err(RecvTimeoutError::Disconnected) => {
            Err("Could not read that session's conversation.".into())
        }
    }
}

/// One session's conversation, read from the harness files. Called off the driver thread.
fn read_transcript(
    home: &dyn Home,
    workspace_id: &str,
    record: &str,
    raw: bool,
) -> Result<Option<String>, String> {
    use crate::activity::digest;
    use crate::workflow::artifact;
    let workspace = home
        .store()
        .workspace(workspace_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "The workspace is gone.".to_owned())?;
    let conversation = digest::one(
        home.store(),
        &workspace,
        record,
        &sources(home),
        crate::store::now_ms(),
    )
    .map_err(|error| error.to_string())?;
    let Some(conversation) = conversation else {
        return Ok(None);
    };
    artifact::conversation_text(std::slice::from_ref(&conversation), record, raw)
}

/// Where the agents keep their conversations, in the environment they are launched in.
fn sources(home: &dyn Home) -> Sources {
    let env = home.env();
    Sources::from_env(&|name| env.vars.get(name).cloned())
}

/// A workspace and its folder, when that is still there.
fn folder_of(
    home: &dyn Home,
    workspace_id: &str,
) -> Result<(crate::store::WorkspaceRow, std::path::PathBuf), String> {
    let row = home
        .store()
        .workspace(workspace_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "That workspace no longer exists.".to_owned())?;
    let root = std::path::PathBuf::from(&row.path);
    if !root.is_dir() {
        return Err(format!("{} does not exist any more.", row.path));
    }
    Ok((row, root))
}

/// What the driver cannot do by itself, done for the home it drives.
struct HomeHands<'a>(&'a Arc<dyn Home>);

impl Hands for HomeHands<'_> {
    fn start(&self, workspace_id: &str, request: HarnessRequest) -> Result<SessionInfo, String> {
        let home = self.0;
        let settings = home.settings();
        let session = Launcher {
            store: home.store(),
            host: home.terminals(),
            env: &home.env(),
            harnesses: &settings.harnesses,
            instructions: &settings.instructions,
            activity: &settings.activity,
            launched_by: LaunchedBy::App,
            data_dir: home.data_dir(),
        }
        .in_workspace(workspace_id, Launch::Harness(request), SIZE)
        .map_err(|error| error.message)?;
        home.changed(Change::SessionStarted {
            workspace_id: workspace_id.to_owned(),
            session_id: session.id.0.clone(),
        });
        Ok(session)
    }

    fn notify(&self, title: &str, body: Option<&str>) -> Result<(), String> {
        self.0.notify(title, body)
    }

    fn handoff(&self, workspace_id: &str) -> Option<String> {
        use crate::activity::handoff;
        let home = &**self.0;
        let (row, root) = folder_of(home, workspace_id).ok()?;
        let git = crate::git::Git::new(&home.env()).ok()?;
        let mut facts = handoff::facts(
            home.store(),
            &git,
            &root,
            &row.id,
            row.base_branch.as_deref(),
        )
        .ok()?;
        facts.said = crate::activity::digest::packet_section(
            home.store(),
            &row,
            &sources(home),
            crate::store::now_ms(),
        )
        .unwrap_or(None);
        Some(handoff::render(&facts))
    }

    fn approval_code(&self, run_id: &str, step_id: &str, code: &str) {
        remember_approval_code(run_id, step_id, code);
    }

    fn include_approval_code(&self) -> bool {
        self.0.settings().workflows.show_approval_code()
    }

    fn conversation(
        &self,
        workspace_id: &str,
        pty_id: &str,
        raw: bool,
        run_id: &str,
        step_id: &str,
    ) -> Result<Conversation, String> {
        use crate::launch::RECORD_LABEL;
        // The terminal id is not the session record. The record is what the transcript is filed
        // under. Tool output is not in those turns, and this does not read the terminal scrollback.
        let record = self
            .0
            .terminals()
            .list()
            .into_iter()
            .find(|session| session.id.0 == pty_id)
            .and_then(|session| session.labels.get(RECORD_LABEL).cloned());
        let Some(record) = record else {
            return Ok(Conversation::Ready(None));
        };
        // Reading a transcript walks the harness's files. That stays off this thread, which is
        // also what moves every other run on. One read per session is reused until it finishes
        // or it has had TRANSCRIPT_LIMIT. A second call does not start a second thread.
        poll_transcript(self.0, run_id, step_id, workspace_id, &record, raw)
    }

    fn pr_posts(&self, workspace_id: &str, pr: &crate::workflow::runs::PrFacts) -> PrAsk {
        // Found here, quickly; `gh` itself runs in the job, on the driver's forge thread. A link
        // needs no repository around it: one elsewhere is asked about from anywhere, should the
        // workspace's folder have gone.
        let folder = folder_of(&**self.0, workspace_id)
            .map(|(_, root)| root)
            .or_else(|error| match pr.elsewhere {
                Some(_) => Ok(std::env::temp_dir()),
                None => Err(error),
            });
        let found = folder.and_then(|root| {
            Gh::find(&self.0.env())
                .map(|gh| (gh, root))
                .ok_or_else(|| "The GitHub CLI (`gh`) is not on your PATH.".to_owned())
        });
        // The workspace's own by its number, one elsewhere by its link.
        let selector = pr.selector();
        Box::new(move || {
            let (gh, root) = found?;
            gh.pr_posts_of(&root, &selector, driver::FORGE_LIMIT)
                .map_err(|error| error.to_string())
        })
    }

    fn branch_pull_requests(&self, workspace_id: &str) -> BranchPr {
        let workspace = match self.0.store().workspace(workspace_id) {
            Ok(Some(workspace)) => workspace,
            Ok(None) => return Box::new(|| Err("The workspace is gone.".to_owned())),
            Err(error) => {
                let message = error.to_string();
                return Box::new(move || Err(message));
            }
        };
        let env = self.0.env();
        Box::new(move || {
            let git = crate::git::Git::new(&env).map_err(|error| error.to_string())?;
            crate::workflow::runs::branch_pull_requests(Gh::find(&env).as_ref(), &git, &workspace)
        })
    }

    fn open_pull_request(&self, workspace_id: &str) -> OpenPr {
        let workspace = match self.0.store().workspace(workspace_id) {
            Ok(Some(workspace)) => workspace,
            Ok(None) => {
                return Box::new(|| Err("The workspace is gone.".to_owned()));
            }
            Err(error) => {
                let message = error.to_string();
                return Box::new(move || Err(message));
            }
        };
        let env = self.0.env();
        Box::new(move || {
            let git = crate::git::Git::new(&env).map_err(|error| error.to_string())?;
            let found =
                crate::workflow::runs::pull_request_of(Gh::find(&env).as_ref(), &git, &workspace)?;
            Ok(found
                .filter(|pr| pr.state == crate::forge::PullRequestState::Open)
                .map(crate::workflow::runs::PrFacts::own))
        })
    }
}
