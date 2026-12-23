//! Remote: this computer as a host on a Yardsort server, and the devices its person lets in.
//! See [`yardsort_core::remote::host`] for what is kept where, and
//! [docs/design/27-remote-r2.md](../../docs/design/27-remote-r2.md) for the design.
//!
//! **Still under development, and off until the person turns it on and signs in.** Until then
//! nothing connects. A host that is on keeps a link to its server's relay
//! ([`remote_host::Connector`]) from the moment the app starts, and paired devices reach it
//! through that.
//!
//! The host signs in through the system browser, like any device, and keeps its refresh
//! credential in the OS credential store (or `YARDSORT_CREDENTIALS_DIR`, a directory only its
//! owner can read, where there is none). The webview never sees a credential: it sees whether
//! Remote is on, the pairing code and QR code while one is shown, and the devices let in.
//!
//! What a host does at its server is [`remote_host::account`], shared with a headless host; this
//! is the window's side of it. Only these commands answer a device or say whether one is asked
//! about, and only the desktop calls them. Nothing in `ys`, and nothing an agent can reach, does.
//!
//! **Asking first** (Settings → Remote), a device waits for the person here. Otherwise one of this
//! computer's account is let in as it asks, and the window says so ([`RemoteDeviceLetIn`]).
//!
//! **A device asking is shown at once.** The relay tells the host on its link
//! ([`HostNotice`]); the app then asks the server, as Settings → Remote does, and tells the window
//! of the request only if the server has it waiting ([`RemotePairingRequested`]). The window
//! offers the answer; it never answers by itself.

use std::sync::{Arc, OnceLock};

use pty_host::{SessionInfo, SessionState};
use remote_client::SIGN_IN_TIMEOUT;
use remote_host::account::{self, Answer, Failure, Home, LetIn, Remote, Request};
use remote_host::computer::one::{self, AccountDevice, Keep, Two};
use remote_host::computer::{self, Computer, ComputerHome};
use remote_proto::account::{DeviceKind, NewDevice, Secret};
use remote_proto::{Platform, ProjectGrant, Scope};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;
use tauri_specta::Event;
use yardsort_core::remote::host::{self, CredentialStore, FileCredentials, LocalGrant};
use yardsort_core::remote::serve::Context;
use yardsort_core::remote::start::{Starter, Starting};
use yardsort_core::remote::workflow::WorkflowGate;
use yardsort_core::remote::{HostIdentity, PullRequests, TestGate};
use yardsort_core::settings::SettingsFile;
use yardsort_core::store::{RemoteOpened, Store};

pub mod sync;

use crate::error::{IpcError, IpcResult};
use crate::state::{blocking, AppState};
use crate::{quit, updates};

/// A directory to keep the host's credential in, instead of the OS credential store.
pub const CREDENTIALS_DIR_VAR: &str = "YARDSORT_CREDENTIALS_DIR";
const KEYRING_SERVICE: &str = "dev.yardsort.app";

/// The host's session with its server and its sign-in waiting for the browser.
#[derive(Default)]
pub struct RemoteState {
    account: Remote,
    signing_in: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

/// This app as a computer on its account: its records and terminals, the window to tell of a device
/// asking, and the other computers it reaches ([`crate::computers`]).
pub(crate) struct AppHome {
    app: AppHandle,
    git: OnceLock<Option<yardsort_core::git::Git>>,
    starting: Arc<AppStarting>,
    pulls: Arc<crate::publish::lent::AppPulls>,
}

impl AppHome {
    pub(crate) fn new(app: &AppHandle) -> Self {
        Self {
            app: app.clone(),
            git: OnceLock::new(),
            starting: Arc::new(AppStarting(app.clone())),
            pulls: Arc::new(crate::publish::lent::AppPulls::new(app)),
        }
    }

    fn state(&self) -> &AppState {
        self.app.state::<AppState>().inner()
    }
}

/// Something sync carries changed here, as a note did: run a pass, when Remote is on.
pub(crate) fn wake_sync(app: &AppHandle) {
    remote_host::sync::wake(&AppHome::new(app));
}

impl Home for AppHome {
    fn remote(&self) -> &Remote {
        &self.state().remote.account
    }

    fn store(&self) -> &Store {
        &self.state().store
    }

    fn settings(&self) -> &SettingsFile {
        &self.state().settings
    }

    fn credentials(&self) -> account::Result<Box<dyn CredentialStore>> {
        credentials()
    }

    fn serve(&self, f: &mut dyn FnMut(&Context<'_>)) {
        let state = self.state();
        let Some(git) = self
            .git
            .get_or_init(|| yardsort_core::git::Git::new(&state.env()).ok())
        else {
            return;
        };
        let Ok(Some(row)) = state.store.remote_host() else {
            return;
        };
        let Ok(id) = remote_proto::HostId::new(row.host_id) else {
            return;
        };
        let conversations = yardsort_core::remote::Conversations {
            sources: crate::conversations::sources(state),
            data_dir: state.data_dir.clone(),
        };
        let notifications = self.app.try_state::<yardsort_core::notifications::Keeper>();
        f(&Context {
            store: &state.store,
            git,
            terminals: state.host.as_ref(),
            host: &HostIdentity { id, name: row.name },
            interactive: state.host.shares_control(),
            starting: Some(Arc::clone(&self.starting) as Arc<dyn Starting>),
            workflow: Some(Arc::new(AppWorkflows(self.app.clone())) as Arc<dyn WorkflowGate>),
            conversations: Some(&conversations),
            tests: Some(Arc::new(AppTests(self.app.clone())) as Arc<dyn TestGate>),
            pulls: Some(Arc::clone(&self.pulls) as Arc<dyn PullRequests>),
            notifications: notifications.as_ref().map(|keeper| keeper.inner()),
        });
    }

    fn asked(&self, request: Request) {
        let _ = RemotePairingRequested {
            request: request.into(),
        }
        .emit(&self.app);
    }

    fn let_in(&self, device: LetIn) {
        let _ = RemoteDeviceLetIn::from(device).emit(&self.app);
    }

    fn devices_changed(&self) {
        computer::relist_soon(self);
    }

    fn link_kept(&self) {
        crate::keeper::settle(&self.app);
    }

    fn synced(&self) {
        let _ = sync::SyncChanged {}.emit(&self.app);
    }
}

impl ComputerHome for AppHome {
    fn computer(&self) -> &Computer {
        &self.state().computers.computer
    }

    fn client_name(&self) -> String {
        format!(
            "yardsort-desktop/{} ({})",
            env!("CARGO_PKG_VERSION"),
            match Platform::current() {
                Platform::Macos => "macos",
                Platform::Windows => "windows",
                _ => "linux",
            }
        )
    }

    fn changed(&self) {
        let _ = crate::computers::OtherComputersChanged {}.emit(&self.app);
    }

    fn notifications_changed(&self) {
        crate::notifications::changed(&self.app);
    }
}

/// The desktop workflow driver, as a phone's channel reaches it. The code stays in the
/// driver. This only hands it to the phone that asked, over the relay.
struct AppWorkflows(AppHandle);

impl WorkflowGate for AppWorkflows {
    fn challenge(
        &self,
        store: &Store,
        run_id: &str,
        step_id: &str,
    ) -> yardsort_core::store::StoreResult<Option<String>> {
        match self.0.try_state::<crate::workflows::Driver>() {
            Some(driver) => driver.code_for_phone(store, run_id, step_id),
            None => Ok(None),
        }
    }

    fn wake(&self) {
        if let Some(driver) = self.0.try_state::<crate::workflows::Driver>() {
            driver.wake();
        }
    }
}

/// The app's smoke test runner, as a device's answer reaches it: the window reloads its runs,
/// and the driver looks at them now, so a run let go starts at once.
struct AppTests(AppHandle);

impl TestGate for AppTests {
    fn decided(&self) {
        crate::smoke::changed(&self.0);
    }
}

/// What a device's channel starts agents with: this app's own settings, worktree folder and
/// terminals, as the window's composer uses them.
struct AppStarting(AppHandle);

impl AppStarting {
    fn with<T>(&self, f: impl FnOnce(&Starter<'_>) -> IpcResult<T>) -> IpcResult<T> {
        let state = self.0.state::<AppState>();
        let env = state.env();
        let settings = state.settings.get();
        let git = yardsort_core::git::Git::new(&env)?;
        let worktree_root = state.worktree_root()?;
        f(&Starter {
            store: &state.store,
            git: &git,
            terminals: state.host.as_ref(),
            env: &env,
            settings: &settings,
            worktree_root: &worktree_root,
            data_dir: &state.data_dir,
        })
    }

    /// [`with`](Self::with), for what changes a workspace's pull requests when it is done: its
    /// project's are read again at the next question, not when what was read grows old.
    fn changing<T>(
        &self,
        workspace: &str,
        f: impl FnOnce(&Starter<'_>) -> IpcResult<T>,
    ) -> IpcResult<T> {
        self.with(|starter| {
            // Whatever the answer: a push or a merge can have its effect and still end in an error.
            let done = f(starter);
            if let Ok(Some(row)) = starter.store.workspace(workspace) {
                crate::publish::lent::changed(&self.0, &row.project_id);
            }
            done
        })
    }

    /// A device renamed, archived or deleted a workspace, or cloned a project: the window reads
    /// its projects again.
    fn changed(&self) {
        let _ = RemoteChangedProjects {}.emit(&self.0);
        crate::notifications::reread(&self.0);
    }

    /// An agent was started from a device: the window shows its tab, and the workspace when
    /// it is new, as for one a workflow started.
    fn started(&self, workspace_id: &str, session: &SessionInfo) {
        let state = self.0.state::<AppState>();
        crate::activity::launched(&state);
        let _ = crate::workflows::SessionStarted {
            workspace_id: workspace_id.to_owned(),
            session_id: session.id.0.clone(),
        }
        .emit(&self.0);
    }
}

impl Starting for AppStarting {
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
        let (workspace, session) = self.with(|starter| starter.workspace(new))?;
        self.started(&workspace, &session);
        Ok((workspace, session))
    }

    fn shell(&self, workspace: &str) -> IpcResult<SessionInfo> {
        let session = self.with(|starter| starter.shell(workspace))?;
        self.started(workspace, &session);
        Ok(session)
    }

    fn branches(&self, project: &str) -> IpcResult<remote_proto::ProjectBranches> {
        self.with(|starter| starter.branches(project))
    }

    fn clone_project(&self, remote: &str, name: Option<&str>) -> IpcResult<(String, String)> {
        let cloned = self.with(|starter| starter.clone_project(remote, name))?;
        self.changed();
        Ok(cloned)
    }

    fn rename(&self, workspace: &str, name: &str) -> IpcResult<()> {
        self.with(|starter| starter.rename(workspace, name))?;
        self.changed();
        Ok(())
    }

    fn archive(&self, workspace: &str, force: bool) -> IpcResult<()> {
        self.with(|starter| starter.archive(workspace, force))?;
        self.changed();
        Ok(())
    }

    fn delete(&self, workspace: &str, force: bool) -> IpcResult<()> {
        self.with(|starter| starter.delete(workspace, force))?;
        self.changed();
        Ok(())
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
        let session = self.with(|starter| starter.session(workspace, harness, prompt))?;
        self.started(workspace, &session);
        Ok(session)
    }

    fn resume(&self, session: &str, prompt: Option<&str>) -> IpcResult<SessionInfo> {
        let info = self.with(|starter| starter.resume(session, prompt))?;
        if let Some(workspace) = info.labels.get(yardsort_core::launch::WORKSPACE_LABEL) {
            self.started(workspace, &info);
        }
        Ok(info)
    }

    fn definitions(&self) -> Vec<yardsort_core::harness::HarnessDef> {
        let state = self.0.state::<AppState>();
        yardsort_core::remote::start::definitions(&state.settings.get().harnesses, &state.env())
    }

    fn data_dir(&self) -> std::path::PathBuf {
        self.0.state::<AppState>().data_dir.clone()
    }
}

/// Keep a link to the relay, when Remote is on: at start, and once it is turned on. Needs a
/// Tokio runtime: call it from async code.
pub fn connect(app: &AppHandle) {
    account::connect(&Arc::new(AppHome::new(app)));
    // With Remote off no link is kept, and what an earlier run left for the login goes.
    crate::keeper::settle(app);
}

/// A device through Remote changed this computer's projects or workspaces without starting
/// anything: a workspace renamed, archived or deleted, or a repository cloned and added. The
/// window reads its projects again.
#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct RemoteChangedProjects {}

/// A device asks to be let in: shown in the window wherever it is, until answered or lapsed.
#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct RemotePairingRequested {
    pub request: RemoteRequest,
}

/// A device of this computer's account was let in without asking. The window says so, which is
/// how one that is not the person's is seen.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDeviceLetIn {
    pub grant_id: String,
    /// What it is on the account, to be taken off it.
    pub device_id: String,
    pub device_name: String,
}

impl From<LetIn> for RemoteDeviceLetIn {
    fn from(device: LetIn) -> Self {
        Self {
            grant_id: device.grant_id,
            device_id: device.device_id,
            device_name: device.device_name,
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStatus {
    /// The account this computer is signed in to, when it is.
    pub account: Option<RemoteAccount>,
    /// Why it still has two sign-ins, one from before a computer had one for everything.
    pub two: Option<RemoteTwo>,
    /// It was moved to letting its account's devices in, and its person has not been told.
    pub opened: bool,
    /// It stays reachable while the window is closed.
    pub stays_reachable: bool,
    /// It came to stay reachable with an update, and its person has not been told.
    pub stays_untold: bool,
    /// This computer as a host, while the account's other devices may use it.
    pub host: Option<RemoteHost>,
    /// The devices let in here.
    pub devices: Vec<RemoteDevice>,
    /// A sign-in is waiting for the browser.
    pub signing_in: bool,
    /// A new device waits for an answer here. While Remote is off, whether one will once it is on.
    pub ask_first: bool,
    /// Where the host's credential is kept: the OS credential store, or a directory.
    pub credentials: String,
    /// Set while this computer's terminals run in a daemon that cannot share them.
    pub earlier_daemon: Option<RemoteEarlierDaemon>,
    /// The server and name Remote was last turned on with, to offer again once it is off.
    pub last_server_url: Option<String>,
    pub last_name: Option<String>,
}

/// A daemon from before leases, kept for the programs running in it, and what replacing it stops.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteEarlierDaemon {
    /// The Yardsort version that started it.
    pub version: Option<String>,
    /// The running agents, as ids the frontend can match to its tabs.
    pub agents: Vec<String>,
    /// How many running sessions are not agents.
    pub shells: u32,
}

/// What this computer is signed in to.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAccount {
    pub server_url: String,
    /// What this computer is called there.
    pub name: String,
    /// Who it signed in as, as the identity provider said; `None` when it would not say, or for a
    /// sign-in from before this was kept.
    pub email: Option<String>,
}

/// Why this computer has two sign-ins: one it is reached by, one it reaches others by.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RemoteTwo {
    /// The server has to be updated before one can do for both.
    OldServer,
    /// They are in different accounts: the person says which stays.
    Accounts {
        host: RemoteAccount,
        computer: RemoteAccount,
    },
}

/// Which of two sign-ins stays.
#[derive(Debug, Clone, Copy, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum RemoteKeep {
    /// The one this computer is reached by.
    Host,
    /// The one it reaches others by.
    Computer,
}

/// A device signed in to this computer's account.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAccountDevice {
    pub id: String,
    pub name: String,
    /// A computer, which can run agents, and not a phone.
    pub computer: bool,
    /// This computer.
    pub current: bool,
    pub last_seen_at: Option<f64>,
    /// The host it is, when the account's devices may use it.
    pub host_id: Option<String>,
    /// Whether it is connected now; `None` when it is no host, or the server does not say.
    pub online: Option<bool>,
}

impl From<AccountDevice> for RemoteAccountDevice {
    fn from(device: AccountDevice) -> Self {
        Self {
            id: device.id,
            name: device.name,
            computer: device.computer,
            current: device.current,
            last_seen_at: device.last_seen_at.map(|at| at as f64),
            host_id: device.host,
            online: device.online,
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHost {
    pub server_url: String,
    pub name: String,
    pub since: f64,
    /// Who it signed in as, as the identity provider said; `None` when it would not say, or for a
    /// sign-in from before this was kept.
    pub email: Option<String>,
    /// The link to the server's relay.
    pub link: RemoteLink,
}

/// Where this computer's link to the relay stands.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RemoteLink {
    /// Not kept: the app has not started it.
    Off,
    Connecting,
    Connected {
        /// Devices connected through it now.
        devices: u32,
    },
    /// Not connected; trying again soon.
    Waiting {
        why: String,
        #[serde(rename = "retryInMs")]
        retry_in_ms: u32,
    },
    /// Given up: signed out at the server, or this host was removed there.
    Stopped {
        why: String,
    },
}

fn link(app: &AppHandle) -> RemoteLink {
    let Some(status) = account::link(&AppHome::new(app)) else {
        return RemoteLink::Off;
    };
    match status {
        remote_host::Status::Connecting => RemoteLink::Connecting,
        remote_host::Status::Connected { devices } => RemoteLink::Connected {
            devices: u32::try_from(devices).unwrap_or(u32::MAX),
        },
        remote_host::Status::Waiting { why, retry_in } => RemoteLink::Waiting {
            why,
            retry_in_ms: u32::try_from(retry_in.as_millis()).unwrap_or(u32::MAX),
        },
        remote_host::Status::Stopped { why } => RemoteLink::Stopped { why },
    }
}

/// Remote as the host dashboard shows it: the server, this computer's name there, the account it
/// signed in to, the link in words and how many devices are let in. `None` while Remote is off.
pub(crate) fn for_dashboard(app: &AppHandle) -> Option<host_dashboard::RemoteLink> {
    let state = app.state::<AppState>();
    let row = state.store.remote_host().ok().flatten()?;
    Some(host_dashboard::RemoteLink {
        server_url: row.server_url,
        name: row.name,
        email: row.email,
        link: match link(app) {
            RemoteLink::Off => "not kept".into(),
            RemoteLink::Connecting => "connecting".into(),
            RemoteLink::Connected { devices } => {
                format!("connected, {devices} device(s) on it now")
            }
            RemoteLink::Waiting { why, retry_in_ms } => {
                format!("waiting ({why}); trying again in {}s", retry_in_ms / 1000)
            }
            RemoteLink::Stopped { why } => {
                format!("stopped: {why} Sign in again in Yardsort, under Settings → Remote.")
            }
        },
        devices: host::local_grants(&state.store)
            .map(|grants| grants.len())
            .unwrap_or(0),
        asks_first: state.settings.get().remote.asks_first(),
    })
}

/// Clone a repository into the folder for clones and add it as a project, as a device let in
/// with typing can ask for: its id and its name. The window reads its projects again.
pub(crate) fn clone_for_dashboard(app: &AppHandle, remote: &str) -> IpcResult<(String, String)> {
    AppStarting(app.clone()).clone_project(remote, None)
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDevice {
    pub grant_id: String,
    pub device_id: String,
    pub name: String,
    /// It may type into terminals, not only watch them.
    pub control: bool,
    /// The projects it reaches; `None` for all of them.
    pub projects: Option<Vec<String>>,
    pub approved_at: f64,
}

/// What to show for a device to pair: the code to type, and a QR code holding the secret.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemotePairing {
    pub code: String,
    /// An SVG image of the QR code: the server's address and the offer's secret.
    pub qr_svg: String,
    pub expires_in_ms: u32,
}

/// An account's export, saved: where, and how much it holds.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteExported {
    pub path: String,
    pub devices: u32,
    pub hosts: u32,
    pub records: u32,
}

/// An account, deleted at its server: how much went with it.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDeleted {
    pub devices: u32,
    pub hosts: u32,
    pub records: u32,
}

/// A device that redeemed this host's code and waits for an answer.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRequest {
    pub grant_id: String,
    pub device_name: String,
    /// It asked to type into terminals, not only watch.
    pub wants_control: bool,
    /// It asked to read or decide a workflow.
    pub wants_workflows: bool,
    pub expires_in_ms: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRequests {
    pub requests: Vec<RemoteRequest>,
    /// The devices let in here, after the server's word on which are still in force.
    pub status: RemoteStatus,
}

/// The host's person's answer.
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum RemoteAnswer {
    Deny,
    Allow {
        /// Typing into terminals too, if the device asked for it.
        control: bool,
        /// Approving or answering workflows, if the device asked for it.
        #[serde(default)]
        workflows: bool,
        /// Only these projects; all of them when absent.
        projects: Option<Vec<String>>,
    },
}

/// What to do once signed out at the server.
const AGAIN: &str = "Sign in again in Settings → Remote.";

/// A failure as the window shows it: signed out in the host's own words, it adds where to sign in
/// again. The server's own refusal already ends "Sign in again.", and is shown as it is.
fn ipc(failure: Failure) -> IpcError {
    if failure.needs_where_to_sign_in() {
        IpcError::new(failure.code, format!("{} {AGAIN}", failure.message))
    } else {
        IpcError::new(failure.code, failure.message)
    }
}

fn store_failed(error: impl std::fmt::Display) -> IpcError {
    IpcError::new("remote_store", error.to_string())
}

/// Where the host's credential is kept.
pub(crate) fn credentials() -> account::Result<Box<dyn CredentialStore>> {
    match std::env::var_os(CREDENTIALS_DIR_VAR) {
        Some(dir) => Ok(Box::new(
            FileCredentials::new(dir).map_err(|e| Failure::new("remote_credentials", e))?,
        )),
        None => Ok(Box::new(Keyring)),
    }
}

/// [`credentials`], for a program with nobody at it. On Linux, reading from a locked credential
/// store asks its person for a password, and a sign-in that cannot be read is tried again within
/// seconds. Asked for once and refused, it is not asked for again until the window opens.
pub(crate) fn credentials_asked_once() -> account::Result<Box<dyn CredentialStore>> {
    if std::env::var_os(CREDENTIALS_DIR_VAR).is_some() || !cfg!(target_os = "linux") {
        return credentials();
    }
    static REFUSED: OnceLock<String> = OnceLock::new();
    Ok(Box::new(AskedOnce {
        read: Keyring::read,
        refused: &REFUSED,
    }))
}

struct AskedOnce<'a> {
    read: fn(&str) -> keyring::Result<Option<Secret>>,
    refused: &'a OnceLock<String>,
}

impl CredentialStore for AskedOnce<'_> {
    fn get(&self, name: &str) -> Result<Option<Secret>, String> {
        if let Some(why) = self.refused.get() {
            return Err(why.clone());
        }
        (self.read)(name).map_err(|error| {
            // It is there and gave nothing away: its password was asked for and not given.
            if matches!(error, keyring::Error::NoStorageAccess(_)) {
                let _ = self.refused.set(error.to_string());
            }
            error.to_string()
        })
    }

    fn set(&self, name: &str, secret: &Secret) -> Result<(), String> {
        Keyring.set(name, secret)
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        Keyring.delete(name)
    }
}

fn credentials_label() -> String {
    match std::env::var_os(CREDENTIALS_DIR_VAR) {
        Some(dir) => format!("in {}", std::path::Path::new(&dir).display()),
        None => "in this computer's credential store".into(),
    }
}

/// The OS credential store: the Keychain, Credential Manager, or the Secret Service.
struct Keyring;

impl Keyring {
    fn read(name: &str) -> keyring::Result<Option<Secret>> {
        match keyring::Entry::new(KEYRING_SERVICE, name)?.get_password() {
            Ok(secret) => Ok(Some(Secret::new(secret))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

impl CredentialStore for Keyring {
    fn get(&self, name: &str) -> Result<Option<Secret>, String> {
        Self::read(name).map_err(|e| e.to_string())
    }

    fn set(&self, name: &str, secret: &Secret) -> Result<(), String> {
        keyring::Entry::new(KEYRING_SERVICE, name)
            .and_then(|entry| entry.set_password(secret.expose()))
            .map_err(|e| e.to_string())
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, name).map_err(|e| e.to_string())?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

fn status(app: &AppHandle) -> IpcResult<RemoteStatus> {
    let state = app.state::<AppState>();
    let state = state.inner();
    let last = state.settings.get().remote;
    let host = state.store.remote_host().map_err(store_failed)?;
    let computer = state.store.remote_computer().map_err(store_failed)?;
    let as_host = host.as_ref().map(|h| RemoteAccount {
        server_url: h.server_url.clone(),
        name: h.name.clone(),
        email: h.email.clone(),
    });
    let as_computer = computer.map(|c| RemoteAccount {
        server_url: c.server_url,
        name: c.name,
        email: c.email,
    });
    let two = match (one::two(&AppHome::new(app)), &as_host, &as_computer) {
        (Some(Two::OldServer), Some(_), Some(_)) => Some(RemoteTwo::OldServer),
        (Some(Two::Accounts), Some(host), Some(computer)) => Some(RemoteTwo::Accounts {
            host: host.clone(),
            computer: computer.clone(),
        }),
        _ => None,
    };
    let opened = state.store.remote_opened().map_err(store_failed)? == RemoteOpened::ToTell;
    let devices = match &host {
        Some(_) => host::local_grants(&state.store)
            .map_err(store_failed)?
            .into_iter()
            .map(device)
            .collect(),
        None => Vec::new(),
    };
    // A new sign-in lets the account's devices in unless asking was chosen here.
    let ask_first = match &host {
        Some(_) => last.asks_first(),
        None => last.ask_first == Some(true),
    };
    Ok(RemoteStatus {
        account: as_host.or(as_computer),
        two,
        opened,
        stays_reachable: last.stays_reachable(),
        stays_untold: host.is_some() && last.stay_reachable.is_none(),
        ask_first,
        host: host.map(|h| RemoteHost {
            server_url: h.server_url,
            name: h.name,
            since: h.enabled_at as f64,
            email: h.email,
            link: link(app),
        }),
        devices,
        signing_in: state
            .remote
            .signing_in
            .lock()
            .map(|s| s.is_some())
            .unwrap_or(false),
        credentials: credentials_label(),
        earlier_daemon: earlier_daemon(state),
        last_server_url: last.server_url,
        last_name: last.name,
    })
}

fn earlier_daemon(state: &AppState) -> Option<RemoteEarlierDaemon> {
    // Without a daemon the terminals are in this process, which shares them.
    if state.daemon_client.is_none() || state.host.shares_control() {
        return None;
    }
    Some(earlier_daemon_of(
        state.daemon.version.clone(),
        &state.host.list(),
    ))
}

fn earlier_daemon_of(version: Option<String>, sessions: &[SessionInfo]) -> RemoteEarlierDaemon {
    let agents = quit::agents_among(sessions);
    let running = sessions
        .iter()
        .filter(|session| matches!(session.state, SessionState::Running))
        .count();
    RemoteEarlierDaemon {
        version,
        shells: u32::try_from(running - agents.len()).unwrap_or(u32::MAX),
        agents,
    }
}

fn device(grant: LocalGrant) -> RemoteDevice {
    RemoteDevice {
        grant_id: grant.id.to_string(),
        device_id: grant.grant.device.to_string(),
        name: grant.device_name,
        control: grant.grant.allows(Scope::TerminalControl),
        projects: match grant.grant.projects {
            ProjectGrant::All => None,
            ProjectGrant::Only(projects) => Some(projects.iter().map(|p| p.to_string()).collect()),
        },
        approved_at: grant.approved_at as f64,
    }
}

impl From<Request> for RemoteRequest {
    fn from(request: Request) -> Self {
        Self {
            grant_id: request.grant_id,
            device_name: request.device_name,
            wants_control: request.wants_control,
            wants_workflows: request.wants_workflows,
            expires_in_ms: request.expires_in_ms,
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn remote_status(app: AppHandle) -> IpcResult<RemoteStatus> {
    status_of(app).await
}

async fn status_of(app: AppHandle) -> IpcResult<RemoteStatus> {
    let handle = app.clone();
    blocking(app, move |_| status(&handle)).await
}

/// Sign in at `server_url`, as `name`, through the browser: this computer then reaches the
/// account's others and is reached by its devices, unless it was one that only reaches, and signs
/// in again as that. Waits for the browser, for up to ten minutes, unless
/// [`remote_cancel`] is called.
#[tauri::command]
#[specta::specta]
pub async fn remote_sign_in(
    app: AppHandle,
    server_url: String,
    name: String,
) -> IpcResult<RemoteStatus> {
    let name = name.trim().to_owned();
    let (client, server) = account::prepare(&server_url, &name).await.map_err(ipc)?;
    let only_reaches = {
        let store = &app.state::<AppState>().store;
        store.remote_host().map_err(store_failed)?.is_none()
            && store.remote_computer().map_err(store_failed)?.is_some()
    };
    let is_new = is_no_host(&app)?;
    let sign_in = client
        .begin_sign_in()
        .await
        .map_err(|e| ipc(account::failed(e)))?;
    let (cancel, cancelled) = tokio::sync::oneshot::channel();
    {
        let state = app.state::<AppState>();
        let mut signing_in = state
            .remote
            .signing_in
            .lock()
            .map_err(|_| IpcError::internal("poisoned"))?;
        if signing_in.is_some() {
            return Err(IpcError::new(
                "remote_busy",
                "A sign-in is already waiting for the browser.",
            ));
        }
        *signing_in = Some(cancel);
    }
    let finished = async {
        app.opener()
            .open_url(sign_in.url().as_str(), None::<&str>)
            .map_err(|e| IpcError::new("remote_browser", e.to_string()))?;
        let device = NewDevice {
            name: name.clone(),
            kind: if only_reaches {
                DeviceKind::Computer
            } else {
                DeviceKind::Host
            },
            platform: Platform::current(),
        };
        tokio::select! {
            credentials = sign_in.finish(&client, device, SIGN_IN_TIMEOUT) => credentials.map_err(|e| ipc(account::failed(e))),
            _ = cancelled => Err(IpcError::new("remote_cancelled", "Signing in was cancelled.")),
        }
    }
    .await;
    if let Ok(mut signing_in) = app.state::<AppState>().remote.signing_in.lock() {
        signing_in.take();
    }
    let signed_in = finished?;
    let home = Arc::new(AppHome::new(&app));
    if only_reaches {
        computer::sign_in(&home, client, &server, &name, signed_in)
            .await
            .map_err(ipc)?;
    } else {
        if is_new {
            stays_from_the_start(&app);
        }
        account::enable(&home, client, &server, &name, signed_in)
            .await
            .map_err(ipc)?;
        account::connect(&home);
        computer::start(&home);
    }
    status_of(app).await
}

/// Stop waiting for the browser.
#[tauri::command]
#[specta::specta]
pub async fn remote_cancel(app: AppHandle) -> IpcResult<RemoteStatus> {
    if let Ok(mut signing_in) = app.state::<AppState>().remote.signing_in.lock() {
        if let Some(cancel) = signing_in.take() {
            let _ = cancel.send(());
        }
    }
    status_of(app).await
}

/// Sign this computer out, here and at the server: it reaches nothing and nothing reaches it. Done
/// here even when the server cannot be told, which the error then says.
#[tauri::command]
#[specta::specta]
pub async fn remote_sign_out(app: AppHandle) -> IpcResult<RemoteStatus> {
    let done = one::sign_out(&AppHome::new(&app)).await;
    crate::keeper::settle(&app);
    done.map_err(ipc)?;
    status_of(app).await
}

/// Let the account's other devices use this computer, or stop them. It reaches them either way,
/// and stays signed in.
#[tauri::command]
#[specta::specta]
pub async fn remote_share(app: AppHandle, share: bool) -> IpcResult<RemoteStatus> {
    let home = Arc::new(AppHome::new(&app));
    if share {
        let is_new = is_no_host(&app)?;
        one::share(&home).await.map_err(ipc)?;
        if is_new {
            stays_from_the_start(&app);
        }
        account::connect(&home);
    } else {
        let done = one::unshare(&home).await;
        crate::keeper::settle(&app);
        done.map_err(ipc)?;
    }
    status_of(app).await
}

fn is_no_host(app: &AppHandle) -> IpcResult<bool> {
    let host = app.state::<AppState>().store.remote_host();
    Ok(host.map_err(store_failed)?.is_none())
}

/// This computer is only now one its account's devices may use. It stays reachable unless that was
/// turned off here before, and the switch that says so shows as it does: there is nothing to tell.
fn stays_from_the_start(app: &AppHandle) {
    let settings = &app.state::<AppState>().settings;
    if settings.get().remote.stay_reachable.is_none() {
        // Not written, its person is told once, which does no harm.
        let _ = settings.update(|s| s.remote.stay_reachable = Some(true));
    }
}

/// Set whether this computer stays reachable while the window is closed, from login. Also how its
/// person says they were told that it does.
#[tauri::command]
#[specta::specta]
pub async fn remote_set_stay_reachable(app: AppHandle, stay: bool) -> IpcResult<RemoteStatus> {
    app.state::<AppState>()
        .settings
        .update(|s| s.remote.stay_reachable = Some(stay))
        .map_err(|e| IpcError::new("remote_settings", format!("Could not be saved: {e}")))?;
    crate::keeper::settle(&app);
    status_of(app).await
}

/// The devices let in without asking while the window was closed, for it to say so now. Each is
/// given once, and only while it is still let in.
#[tauri::command]
#[specta::specta]
pub async fn remote_let_in_meanwhile(app: AppHandle) -> IpcResult<Vec<RemoteDeviceLetIn>> {
    blocking(app, |state| {
        let here = host::local_grants(&state.store).map_err(store_failed)?;
        Ok(remote_host::keeper::take_let_in(&state.data_dir)
            .into_iter()
            .filter(|device| here.iter().any(|g| g.id.as_str() == device.grant_id))
            .map(Into::into)
            .collect())
    })
    .await
}

/// Of two sign-ins in different accounts, the one that stays. The other is signed out.
#[tauri::command]
#[specta::specta]
pub async fn remote_keep(app: AppHandle, keep: RemoteKeep) -> IpcResult<RemoteStatus> {
    let keep = match keep {
        RemoteKeep::Host => Keep::Host,
        RemoteKeep::Computer => Keep::Computer,
    };
    let done = one::keep(&Arc::new(AppHome::new(&app)), keep).await;
    crate::keeper::settle(&app);
    done.map_err(ipc)?;
    status_of(app).await
}

/// The person was told that this computer now lets its account's devices in.
#[tauri::command]
#[specta::specta]
pub async fn remote_told_opened(app: AppHandle) -> IpcResult<RemoteStatus> {
    let store = &app.state::<AppState>().store;
    if store.remote_opened().map_err(store_failed)? == RemoteOpened::ToTell {
        store
            .set_remote_opened(RemoteOpened::Settled)
            .map_err(store_failed)?;
    }
    status_of(app).await
}

/// Every device signed in to this computer's account, by the server's word: this one first, then
/// the computers, then the phones.
#[tauri::command]
#[specta::specta]
pub async fn remote_devices(app: AppHandle) -> IpcResult<Vec<RemoteAccountDevice>> {
    let devices = one::devices(&AppHome::new(&app)).await.map_err(ipc)?;
    Ok(devices.into_iter().map(Into::into).collect())
}

/// Sign another device out of the account. What runs on it goes on; it reaches nothing, and
/// nothing reaches it, until it signs in again.
#[tauri::command]
#[specta::specta]
pub async fn remote_remove_device(
    app: AppHandle,
    device_id: String,
) -> IpcResult<Vec<RemoteAccountDevice>> {
    one::remove(&Arc::new(AppHome::new(&app)), &device_id)
        .await
        .map_err(ipc)?;
    remote_devices(app).await
}

/// Set whether a new device of this computer's account waits for an answer here. Turned off, those
/// waiting now are let in.
#[tauri::command]
#[specta::specta]
pub async fn remote_set_ask_first(app: AppHandle, ask: bool) -> IpcResult<RemoteStatus> {
    account::set_ask_first(&AppHome::new(&app), ask)
        .await
        .map_err(ipc)?;
    status_of(app).await
}

/// Make a pairing offer: a code to type, and a QR code, good once for five minutes.
#[tauri::command]
#[specta::specta]
pub async fn remote_pair(app: AppHandle) -> IpcResult<RemotePairing> {
    let offer = account::pair(&AppHome::new(&app)).await.map_err(ipc)?;
    let qr = qrcode::QrCode::new(offer.link.as_bytes())
        .map_err(|e| IpcError::internal(e.to_string()))?;
    let qr_svg = qr
        .render::<qrcode::render::svg::Color<'_>>()
        .min_dimensions(200, 200)
        .quiet_zone(true)
        .build();
    Ok(RemotePairing {
        code: offer.code,
        qr_svg,
        expires_in_ms: offer.expires_in_ms,
    })
}

/// Save everything the server keeps of this computer's account at `path`, as JSON. The person
/// chose `path` in the save dialog, which asked before replacing a file there.
#[tauri::command]
#[specta::specta]
pub async fn remote_export(app: AppHandle, path: String) -> IpcResult<RemoteExported> {
    let export = one::export(&AppHome::new(&app)).await.map_err(ipc)?;
    remote_host::export::save(&export, std::path::Path::new(&path), true).map_err(ipc)?;
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    Ok(RemoteExported {
        path,
        devices: count(export.account.devices.len()),
        hosts: count(export.account.hosts.len()),
        records: count(export.records.len()),
    })
}

/// Delete this computer's account at its server, for every device: the person typed the
/// confirmation in the window, and now signs in again in the browser, which is what deletes.
/// Waits for the browser, for up to ten minutes, unless [`remote_cancel`] is called. Afterwards
/// Remote is off here; nothing on this computer is touched.
#[tauri::command]
#[specta::specta]
pub async fn remote_delete_account(app: AppHandle) -> IpcResult<RemoteDeleted> {
    let home = AppHome::new(&app);
    let (_client, sign_in) = one::begin_delete(&home).await.map_err(ipc)?;
    let (cancel, cancelled) = tokio::sync::oneshot::channel();
    {
        let state = app.state::<AppState>();
        let mut signing_in = state
            .remote
            .signing_in
            .lock()
            .map_err(|_| IpcError::internal("poisoned"))?;
        if signing_in.is_some() {
            return Err(IpcError::new(
                "remote_busy",
                "A sign-in is already waiting for the browser.",
            ));
        }
        *signing_in = Some(cancel);
    }
    let returned = async {
        app.opener()
            .open_url(sign_in.url().as_str(), None::<&str>)
            .map_err(|e| IpcError::new("remote_browser", e.to_string()))?;
        tokio::select! {
            code = sign_in.returned(SIGN_IN_TIMEOUT) => code.map_err(|e| ipc(account::failed(e))),
            _ = cancelled => Err(IpcError::new(
                "remote_cancelled",
                "Deleting was cancelled. Nothing was deleted.",
            )),
        }
    }
    .await;
    if let Ok(mut signing_in) = app.state::<AppState>().remote.signing_in.lock() {
        signing_in.take();
    }
    let deleted = one::finish_delete(&home, sign_in, returned?).await;
    crate::keeper::settle(&app);
    let deleted = deleted.map_err(ipc)?;
    Ok(RemoteDeleted {
        devices: deleted.devices,
        hosts: deleted.hosts,
        records: deleted.records,
    })
}

/// Devices waiting for an answer, and the devices let in here once the server has said which
/// are still in force. The server can take a device off this list, never put one on it.
#[tauri::command]
#[specta::specta]
pub async fn remote_requests(app: AppHandle) -> IpcResult<RemoteRequests> {
    let requests = account::requests(&AppHome::new(&app))
        .await
        .map_err(ipc)?
        .into_iter()
        .map(RemoteRequest::from)
        .collect();
    Ok(RemoteRequests {
        requests,
        status: status_of(app).await?,
    })
}

/// Answer a device that asked to be let in. Allowing gives it what it asked for that viewing
/// (and, with `control`, typing) covers, on the projects chosen; never more than it asked for.
#[tauri::command]
#[specta::specta]
pub async fn remote_answer(
    app: AppHandle,
    grant_id: String,
    answer: RemoteAnswer,
) -> IpcResult<RemoteStatus> {
    let answer = match answer {
        RemoteAnswer::Deny => Answer::Deny,
        RemoteAnswer::Allow {
            control,
            workflows,
            projects,
        } => Answer::Allow {
            control,
            workflows,
            projects,
        },
    };
    account::answer(&AppHome::new(&app), grant_id, answer)
        .await
        .map_err(ipc)?;
    status_of(app).await
}

/// Stop everything in a daemon that cannot share its terminals, and start Yardsort again, so that
/// a current daemon takes over. Only ever on the person's word, once told what it stops. A daemon
/// that does share them is left alone, whatever asked.
#[tauri::command]
#[specta::specta]
pub async fn remote_replace_daemon(app: AppHandle) -> IpcResult<()> {
    let restarting = app.clone();
    blocking(app, |state| {
        if earlier_daemon(state).is_none() {
            return Err(IpcError::new(
                "remote_daemon_current",
                "This computer's terminals can already be shared.",
            ));
        }
        quit::stop_everything(state);
        Ok(())
    })
    .await?;
    quit::past_the_question();
    updates::restart(&restarting).await
}

/// Take a device's grant away. Refused here at once; the server is told too.
#[tauri::command]
#[specta::specta]
pub async fn remote_revoke(app: AppHandle, grant_id: String) -> IpcResult<RemoteStatus> {
    account::revoke(&AppHome::new(&app), grant_id)
        .await
        .map_err(ipc)?;
    status_of(app).await
}

#[cfg(test)]
mod tests {
    use remote_client::ClientError;
    use remote_proto::{ErrorCode, RemoteError};

    use super::*;

    fn session(id: &str, harness: bool, running: bool) -> SessionInfo {
        let mut labels = serde_json::Map::new();
        if harness {
            labels.insert(crate::terminal::HARNESS_LABEL.to_owned(), "claude".into());
        }
        let state = if running {
            serde_json::json!({ "status": "running" })
        } else {
            serde_json::json!({ "status": "exited", "exit": { "code": 0, "success": true } })
        };
        serde_json::from_value(serde_json::json!({
            "id": id, "program": "p", "args": [], "cwd": null, "pid": null,
            "size": { "cols": 80, "rows": 24 }, "labels": labels, "state": state,
            "hasOutput": false, "busy": false, "idleMs": 0,
        }))
        .unwrap()
    }

    /// A credential store that is not up yet as the person logs in is read again; one whose
    /// password was asked for and not given does not ask for it every few seconds.
    #[test]
    fn a_refused_credential_store_is_not_asked_again() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static READS: AtomicUsize = AtomicUsize::new(0);
        let refused = OnceLock::new();
        let store = AskedOnce {
            read: |_| match READS.fetch_add(1, Ordering::SeqCst) {
                0 => Err(keyring::Error::PlatformFailure("not up yet".into())),
                1 => Ok(Some(Secret::new("kept"))),
                _ => Err(keyring::Error::NoStorageAccess("dismissed".into())),
            },
            refused: &refused,
        };
        assert!(store.get("a").unwrap_err().contains("not up yet"));
        assert_eq!(store.get("a").unwrap().unwrap().expose(), "kept");
        for _ in 0..3 {
            assert!(store.get("a").unwrap_err().contains("dismissed"));
        }
        assert_eq!(READS.load(Ordering::SeqCst), 3);
    }

    /// What the person is told replacing the daemon stops: everything still running in it, a
    /// shell at a prompt too, and nothing that has already ended.
    #[test]
    fn replacing_an_earlier_daemon_counts_all_that_it_stops() {
        let sessions = [
            session("agent", true, true),
            session("finished-agent", true, false),
            session("shell", false, true),
            session("finished-shell", false, false),
        ];
        assert_eq!(
            earlier_daemon_of(Some("0.20.0".into()), &sessions),
            RemoteEarlierDaemon {
                version: Some("0.20.0".into()),
                agents: vec!["agent".into()],
                shells: 1,
            }
        );
    }

    /// Signed out at the server, the window adds where to sign in again to the host's own words;
    /// the link's own line, which the account module makes, says only why.
    #[test]
    fn a_refusal_of_this_computers_credential_says_it_was_signed_out() {
        let refused = |code| ClientError::Remote(RemoteError::new(code, "Sign in again."));
        let error = ipc(account::refused_here(refused(ErrorCode::Unauthenticated)));
        assert_eq!(error.code, "remote_signed_out");
        assert_eq!(
            error.message,
            "This computer was signed out at the server. Sign in again in Settings → Remote."
        );
        assert_eq!(
            ipc(account::refused_here(refused(ErrorCode::NotFound))).code,
            "remote_refused"
        );
        // Refused while signing in, or registering: the server's words, said once.
        let theirs = ipc(account::failed(refused(ErrorCode::Unauthenticated)));
        assert_eq!(theirs.code, "remote_signed_out");
        assert_eq!(theirs.message, "Sign in again.");
    }
}
