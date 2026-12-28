//! A host with no window: a profile's records and terminals, served to the devices of its account
//! with nobody at a screen. `yardsort-host` is one, with an operator's commands and a dashboard
//! around it.
//!
//! [`Windowless::start`] does what the app does as it opens, in the same order: it finds the
//! profile's terminal daemon or starts one, settles the records, and drains the activity inbox and
//! keeps the Notifications list from then on. The caller holds the profile's lock before it, and
//! keeps the link after it (`account::connect`), so that one process at a time has the sign-in.
//!
//! [`Windowless::drive`] then carries out the profile's workflow runs and smoke tests, and fires its
//! schedules and triggers, as the app does. While it does, a device with a right to may approve and
//! answer what waits for a person.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::Duration;

use pty_host::{HostEvent, SessionInfo, TerminalHost};
use yardsort_core::daemon::{self, Connected};
use yardsort_core::drivers::{self, Change, Drivers};
use yardsort_core::env::ShellEnv;
use yardsort_core::error::IpcResult;
use yardsort_core::git::Git;
use yardsort_core::notifications;
use yardsort_core::remote::host::CredentialStore;
use yardsort_core::remote::pull::polled::{self, Polled};
use yardsort_core::remote::serve::Context;
use yardsort_core::remote::start::{Starter, Starting};
use yardsort_core::remote::workflow::WorkflowGate;
use yardsort_core::remote::{HostIdentity, PullRequests, TestGate};
use yardsort_core::runtime::{self, InboxWatcher};
use yardsort_core::settings::{Settings, SettingsFile};
use yardsort_core::store::{Store, StoreResult};

use crate::account::{self, Home, LetIn, Remote, Request};

/// How the host's refresh credential is reached, asked each time it is needed.
pub type Credentials = Box<dyn Fn() -> account::Result<Box<dyn CredentialStore>> + Send + Sync>;

/// How the person at this computer is shown a notification: its title and its text, which may hold a
/// one-time code.
pub type Notify = Arc<dyn Fn(&str, Option<&str>) -> Result<(), String> + Send + Sync>;

/// Where a host keeps its things.
pub struct Place {
    /// The database, the daemon's socket and log, and the activity inbox.
    pub data_dir: PathBuf,
    /// `settings.toml`.
    pub settings: PathBuf,
    pub credentials: Credentials,
}

/// What whoever waits for a device is told.
#[derive(Debug, Clone)]
pub enum Told {
    /// A device waits for an answer.
    Asked(Request),
    /// One was let in without asking.
    LetIn(LetIn),
}

pub struct Windowless {
    pub data_dir: PathBuf,
    pub store: Store,
    pub settings: SettingsFile,
    /// The daemon, while serving. Signing in needs none.
    pub terminals: Option<Connected>,
    credentials: Credentials,
    remote: Remote,
    env: OnceLock<Arc<ShellEnv>>,
    git: OnceLock<Option<Git>>,
    /// Devices asking to be let in, or let in, for whoever is waiting for one.
    asked: tokio::sync::broadcast::Sender<Told>,
    /// The activity inbox's watcher, while serving.
    watcher: OnceLock<InboxWatcher>,
    /// What a device that may type starts agents with.
    starting: Arc<WindowlessStarting>,
    /// What keeps this host's Notifications list, for the devices that read it. It has nobody
    /// here to tell: a device that follows the list is told by its own channel.
    pub notifications: notifications::Keeper,
    /// The projects' pull requests, read here when a device asks about them.
    pulls: Arc<Polled>,
    /// What carries work out, while something does. Weak, since it holds this host.
    driving: Mutex<Weak<Drivers>>,
    /// A device's approvals and answers, on their way to what carries work out.
    gate: Arc<Gate>,
}

impl Windowless {
    /// The profile's records and settings, with the daemon's terminals when it serves them.
    pub fn open(place: Place, terminals: Option<Connected>) -> Result<Arc<Self>, String> {
        let database = place.data_dir.join("yardsort.db");
        let store = Store::open(&database)
            .map_err(|e| format!("Cannot open {}: {e}", database.display()))?;
        let settings = SettingsFile::load(place.settings);
        Ok(Arc::new_cyclic(|home| Self {
            data_dir: place.data_dir,
            store,
            settings,
            terminals,
            credentials: place.credentials,
            remote: Remote::default(),
            env: OnceLock::new(),
            git: OnceLock::new(),
            asked: tokio::sync::broadcast::channel(8).0,
            watcher: OnceLock::new(),
            starting: Arc::new(WindowlessStarting(home.clone())),
            notifications: notifications::Keeper::new(|| {}),
            pulls: Arc::new(pulls(home.clone())),
            driving: Mutex::default(),
            gate: Arc::new(Gate(home.clone())),
        }))
    }

    /// Open the profile and keep its records true from here on, as the app does. Everything but
    /// the link: see [`account::connect`]. `say` is told what went wrong and did not stop it.
    ///
    /// Blocking: it may start the daemon and wait for it. An error when there is none: terminals
    /// in a process with no window would die with it, and nobody would see that they had.
    pub fn start(place: Place, say: &dyn Fn(&str)) -> Result<Arc<Self>, String> {
        // The daemon's events need the host, which needs the daemon: filled in just below.
        // Weak, since the host holds the daemon's client: dropped, it closes its store.
        let shared: Arc<OnceLock<Weak<Self>>> = Arc::new(OnceLock::new());
        let events = shared.clone();
        let connected = daemon::connect(
            &place.data_dir,
            &SettingsFile::load(place.settings.clone()).get().terminals,
            Arc::new(move |event| {
                let Some(home) = events.get().and_then(Weak::upgrade) else {
                    return;
                };
                let mut ended = None;
                if let HostEvent::Exited { id, exit } = &event {
                    ended = runtime::exited(&home.store, &home.data_dir, &id.0, exit);
                    // An agent's last hooks ran just before it exited.
                    home.look_again();
                }
                // The Notifications list hears of a turn that ended and of an agent that stopped.
                home.notifications
                    .observe(&home.store, &event, ended.as_deref());
                // Last, once the session's record is settled: a workflow may wait for it.
                if let Some(drivers) = home.drivers() {
                    drivers.observe(&event);
                }
            }),
        );
        if let Some(problem) = &connected.status.problem {
            say(&format!("the terminal daemon: {problem}"));
        }
        if !connected.status.running {
            return Err(
                "No terminal daemon is running for this profile, and none could be started. \
                 See the daemon's log in the profile."
                    .into(),
            );
        }
        let sessions = connected.host.list();
        let alive: Vec<String> = sessions
            .iter()
            .map(|session| session.id.0.clone())
            .collect();
        let home = Self::open(place, Some(connected))?;
        let settled = runtime::settle_at_start(&home.store, &home.data_dir, &alive)?;
        // After the records are settled: an agent that stopped printing while nothing served, and
        // whatever came to wait meanwhile, is listed from the start.
        home.notifications.start(&home.store, &sessions);
        runtime::track_seen(&home.store, &settled.pull_requests, || {
            Git::new(home.env()).ok()
        });
        match home.watch_inbox() {
            Ok(watcher) => {
                let _ = home.watcher.set(watcher);
            }
            Err(error) => say(&format!("not watching the activity inbox: {error}")),
        }
        let _ = shared.set(Arc::downgrade(&home));
        Ok(home)
    }

    /// Carry out the profile's workflow runs and smoke tests, and fire its schedules and triggers,
    /// for as long as what is returned is kept. Only for whoever holds the profile's lock, and
    /// before the link: a device is told as it connects what it can do here.
    pub fn drive(self: &Arc<Self>, notify: Notify) -> Driving {
        let drivers = Arc::new(Drivers::start(Arc::new(AtWork {
            host: Arc::clone(self),
            notify,
        })));
        *self.driving.lock().unwrap_or_else(PoisonError::into_inner) = Arc::downgrade(&drivers);
        Driving(drivers)
    }

    /// What carries work out here, while something does.
    pub fn drivers(&self) -> Option<Arc<Drivers>> {
        self.driving
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .upgrade()
    }

    /// A smoke test run was let go or refused: look at the runs now.
    pub fn test_decided(&self) {
        self.notifications.look(&self.store);
        if let Some(drivers) = self.drivers() {
            drivers.workflows.wake();
        }
    }

    /// Drain the activity inbox as it fills.
    fn watch_inbox(self: &Arc<Self>) -> Result<InboxWatcher, String> {
        let dir = self.data_dir.clone();
        // Weak: the watcher's thread must not keep the host alive past its stop.
        let home = Arc::downgrade(self);
        runtime::watch_inbox(&self.data_dir, move |cursors| {
            let Some(home) = home.upgrade() else {
                return 0;
            };
            let grok_home = home
                .settings
                .get()
                .activity
                .capture_grok
                .then(|| runtime::grok_home(home.env()))
                .flatten();
            let pending = runtime::drain(&home.store, &dir, grok_home.as_deref(), cursors, || {
                Git::new(home.env()).ok()
            })
            .pending;
            // What agents' hooks reported: a permission asked for, a turn that ended.
            home.notifications.read_events(&home.store);
            pending
        })
        .map_err(|e| e.to_string())
    }

    /// Tell whoever has just begun to wait of the devices that asked before they did. The relay
    /// tells of a request once, and a computer of the account asks by itself, so it has often asked
    /// before its person comes here. One told of twice does no harm: a `pair` ends with one answer.
    pub async fn tell_waiting(&self) {
        if !account::asks_first(self) {
            return;
        }
        for request in account::requests(self).await.unwrap_or_default() {
            let _ = self.asked.send(Told::Asked(request));
        }
    }

    /// Something was launched or exited: drain the inbox now, and follow a harness whose files are
    /// read rather than delivered (Grok) from its first line to its last.
    pub fn look_again(&self) {
        if let Some(watcher) = self.watcher.get() {
            watcher.look_again();
        }
    }

    /// The environment programs are launched in. Blocking on first use: it runs the login shell.
    pub fn env(&self) -> &Arc<ShellEnv> {
        self.env.get_or_init(|| Arc::new(ShellEnv::resolve()))
    }

    /// Git, as programs here run it. Blocking on first use: it resolves the environment.
    pub fn git(&self) -> Option<&Git> {
        self.git.get_or_init(|| Git::new(self.env()).ok()).as_ref()
    }

    pub fn asking(&self) -> tokio::sync::broadcast::Receiver<Told> {
        self.asked.subscribe()
    }

    /// Clone a repository into the folder for clones and add it as a project, as a device's asking
    /// does: its id and its name.
    pub fn clone_project(&self, remote: &str) -> IpcResult<(String, String)> {
        self.starting.clone_project(remote, None)
    }
}

impl Home for Windowless {
    fn remote(&self) -> &Remote {
        &self.remote
    }

    fn store(&self) -> &Store {
        &self.store
    }

    fn settings(&self) -> &SettingsFile {
        &self.settings
    }

    fn credentials(&self) -> account::Result<Box<dyn CredentialStore>> {
        (self.credentials)()
    }

    fn serve(&self, f: &mut dyn FnMut(&Context<'_>)) {
        let Some(terminals) = &self.terminals else {
            return;
        };
        let Some(git) = self.git() else {
            return;
        };
        let Ok(Some(row)) = self.store.remote_host() else {
            return;
        };
        let Ok(id) = remote_proto::HostId::new(row.host_id) else {
            return;
        };
        let drives = self.drivers().is_some();
        let env = self.env();
        let conversations = yardsort_core::remote::Conversations {
            sources: yardsort_core::usage::logs::Sources::from_env(&|name| {
                env.vars.get(name).cloned()
            }),
            data_dir: self.data_dir.clone(),
        };
        f(&Context {
            store: &self.store,
            git,
            terminals: terminals.host.as_ref(),
            host: &HostIdentity { id, name: row.name },
            interactive: terminals.host.shares_control(),
            starting: Some(Arc::clone(&self.starting) as Arc<dyn Starting>),
            workflow: drives.then(|| Arc::clone(&self.gate) as Arc<dyn WorkflowGate>),
            conversations: Some(&conversations),
            tests: drives.then(|| Arc::clone(&self.gate) as Arc<dyn TestGate>),
            pulls: Some(Arc::clone(&self.pulls) as Arc<dyn PullRequests>),
            notifications: Some(&self.notifications),
        });
    }

    fn asked(&self, request: Request) {
        // Nobody waiting is fine: the request waits at the server, and `tell_waiting` finds it.
        let _ = self.asked.send(Told::Asked(request));
    }

    fn let_in(&self, device: LetIn) {
        let _ = self.asked.send(Told::LetIn(device));
    }
}

/// Work being carried out ([`Windowless::drive`]). Dropped, it is told to stop and not waited for.
pub struct Driving(Arc<Drivers>);

impl Driving {
    /// Stop, and wait for each pass under way to end, so that whoever has the profile next finds
    /// nothing half done. A smoke test under way goes on in its own process.
    pub fn stop(&self) {
        self.0.stop();
    }

    /// [`Driving::stop`], but no longer than `limit`: false when something was still at work.
    pub fn stop_within(&self, limit: Duration) -> bool {
        self.0.stop_within(limit)
    }
}

/// The host as the home of what carries work out by itself.
struct AtWork {
    host: Arc<Windowless>,
    notify: Notify,
}

impl drivers::Home for AtWork {
    fn store(&self) -> &Store {
        &self.host.store
    }

    fn data_dir(&self) -> &Path {
        &self.host.data_dir
    }

    fn terminals(&self) -> &dyn TerminalHost {
        let terminals = self.host.terminals.as_ref();
        terminals.expect("only a started host drives").host.as_ref()
    }

    fn env(&self) -> Arc<ShellEnv> {
        Arc::clone(self.host.env())
    }

    fn settings(&self) -> Settings {
        self.host.settings.get()
    }

    /// There is no window to tell: only what this host itself keeps up to date.
    fn changed(&self, change: Change) {
        match change {
            Change::SessionStarted { .. } => self.host.look_again(),
            Change::WorkflowRuns | Change::TestRuns | Change::Schedules | Change::Triggers => {
                self.host.notifications.look(&self.host.store);
            }
            Change::TestResultSent {
                run_id,
                failed: Some(why),
                ..
            } => eprintln!("smoke test run {run_id}: its agent was not told: {why}"),
            Change::TestResultSent { .. } | Change::TestOutput { .. } | Change::WorkflowFiles => {}
        }
    }

    fn notify(&self, title: &str, body: Option<&str>) -> Result<(), String> {
        (self.notify)(title, body)
    }
}

/// What a device decided, handed to what carries work out.
struct Gate(Weak<Windowless>);

impl WorkflowGate for Gate {
    fn challenge(&self, store: &Store, run_id: &str, step_id: &str) -> StoreResult<Option<String>> {
        match self.0.upgrade().and_then(|host| host.drivers()) {
            Some(drivers) => drivers.workflows.code_for_phone(store, run_id, step_id),
            None => Ok(None),
        }
    }

    fn wake(&self) {
        if let Some(drivers) = self.0.upgrade().and_then(|host| host.drivers()) {
            drivers.workflows.wake();
        }
    }
}

impl TestGate for Gate {
    fn decided(&self) {
        if let Some(host) = self.0.upgrade() {
            host.test_decided();
        }
    }
}

/// Pull requests read with this computer's `gh` and its sign-in, in each project's checkout, as
/// the desktop app's window reads them.
fn pulls(home: Weak<Windowless>) -> Polled {
    Polled::new(Arc::new(move |project_id: &str, every_open: bool| {
        let home = home.upgrade()?;
        let git = home.git()?;
        let gh = yardsort_core::forge::Gh::find(home.env());
        polled::read(&home.store, git, gh.as_ref(), project_id, every_open)
    }))
}

/// A device's channel starting agents here, with this host's settings, worktree folder and
/// terminals, as `ys workspace new` uses them.
struct WindowlessStarting(Weak<Windowless>);

impl WindowlessStarting {
    fn with<T>(&self, f: impl FnOnce(&Starter<'_>) -> IpcResult<T>) -> IpcResult<T> {
        let gone = || yardsort_core::error::IpcError::new("host_stopping", "The host is stopping.");
        let home = self.0.upgrade().ok_or_else(gone)?;
        let terminals = home.terminals.as_ref().ok_or_else(gone)?;
        let env = home.env();
        let settings = home.settings.get();
        let git = Git::new(env)?;
        let worktree_root = yardsort_core::workspaces::worktree_root(&settings.workspaces, env)?;
        let done = f(&Starter {
            store: &home.store,
            git: &git,
            terminals: terminals.host.as_ref(),
            env,
            settings: &settings,
            worktree_root: &worktree_root,
            data_dir: &home.data_dir,
        });
        if done.is_ok() {
            home.look_again();
        }
        done
    }

    /// [`with`](Self::with), for what changes a workspace's pull requests when it is done: its
    /// project's are read again at the next question, not when what was read grows old.
    fn changing<T>(
        &self,
        workspace: &str,
        f: impl FnOnce(&Starter<'_>) -> IpcResult<T>,
    ) -> IpcResult<T> {
        // Whatever the answer: a push or a merge can have its effect and still end in an error.
        let done = self.with(f);
        if let Some(home) = self.0.upgrade() {
            if let Ok(Some(row)) = home.store.workspace(workspace) {
                PullRequests::changed(&*home.pulls, &row.project_id);
            }
        }
        done
    }
}

impl Starting for WindowlessStarting {
    fn harnesses(&self) -> Vec<remote_proto::HarnessSummary> {
        self.with(|starter| Ok(starter.harnesses()))
            .unwrap_or_default()
    }

    fn models(
        &self,
        harness: &str,
        project: Option<&str>,
    ) -> IpcResult<remote_proto::HarnessModels> {
        self.with(|starter| starter.models(harness, project))
    }

    fn workspace(
        &self,
        new: &yardsort_core::remote::start::NewWorkspace,
    ) -> IpcResult<(String, SessionInfo)> {
        self.with(|starter| starter.workspace(new))
    }

    fn shell(&self, workspace: &str) -> IpcResult<SessionInfo> {
        self.with(|starter| starter.shell(workspace))
    }

    fn branches(&self, project: &str) -> IpcResult<remote_proto::ProjectBranches> {
        self.with(|starter| starter.branches(project))
    }

    fn clone_project(&self, remote: &str, name: Option<&str>) -> IpcResult<(String, String)> {
        self.with(|starter| starter.clone_project(remote, name))
    }

    fn rename(&self, workspace: &str, name: &str) -> IpcResult<()> {
        self.with(|starter| starter.rename(workspace, name))
    }

    fn archive(&self, workspace: &str, force: bool) -> IpcResult<()> {
        self.with(|starter| starter.archive(workspace, force))
    }

    fn delete(&self, workspace: &str, force: bool) -> IpcResult<()> {
        self.with(|starter| starter.delete(workspace, force))
    }

    fn changes(&self, workspace: &str) -> IpcResult<yardsort_core::changes::ChangeSet> {
        self.with(|starter| starter.changes(workspace))
    }

    fn files(
        &self,
        workspace: &str,
        dir: &str,
    ) -> IpcResult<Vec<yardsort_core::file_tree::FileEntry>> {
        self.with(|starter| starter.files(workspace, dir))
    }

    fn content(
        &self,
        workspace: &str,
        path: &str,
        old_path: Option<&str>,
        of: remote_proto::FileOf,
    ) -> IpcResult<yardsort_core::changes::Content> {
        self.with(|starter| starter.content(workspace, path, old_path, of))
    }

    fn publish(
        &self,
        workspace: &str,
        forge: bool,
    ) -> IpcResult<remote_proto::publish::PublishState> {
        self.with(|starter| starter.publish(workspace, forge))
    }
    fn commit(
        &self,
        workspace: &str,
        message: &str,
    ) -> IpcResult<remote_proto::publish::PublishState> {
        self.with(|starter| starter.commit(workspace, message))
    }
    fn push(&self, workspace: &str) -> IpcResult<remote_proto::publish::PublishState> {
        self.changing(workspace, |starter| starter.push(workspace))
    }
    fn open_pull_request(
        &self,
        workspace: &str,
        title: &str,
        body: &str,
        draft: bool,
    ) -> IpcResult<remote_proto::publish::PullRequestOpened> {
        self.changing(workspace, |starter| {
            starter.open_pull_request(workspace, title, body, draft)
        })
    }
    fn merge_pull_request(
        &self,
        workspace: &str,
        number: u32,
        head_oid: &str,
        method: remote_proto::publish::MergeMethod,
    ) -> IpcResult<()> {
        self.changing(workspace, |starter| {
            starter.merge_pull_request(workspace, number, head_oid, method)
        })
    }

    fn session(
        &self,
        workspace: &str,
        harness: &str,
        prompt: Option<&str>,
    ) -> IpcResult<SessionInfo> {
        self.with(|starter| starter.session(workspace, harness, prompt))
    }

    fn resume(&self, session: &str, prompt: Option<&str>) -> IpcResult<SessionInfo> {
        self.with(|starter| starter.resume(session, prompt))
    }

    fn definitions(&self) -> Vec<yardsort_core::harness::HarnessDef> {
        self.0.upgrade().map_or_else(Vec::new, |home| {
            yardsort_core::remote::start::definitions(&home.settings.get().harnesses, home.env())
        })
    }

    fn data_dir(&self) -> PathBuf {
        self.0
            .upgrade()
            .map(|home| home.data_dir.clone())
            .unwrap_or_default()
    }
}
