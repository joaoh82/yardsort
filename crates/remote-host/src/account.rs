//! The host's account at its server: signing in, the session and its rotating refresh credential,
//! registering as a host, pairing, and the devices let in. The desktop app and a headless host
//! (`yardsort-host`) both run this; each says where its records, settings and credentials are
//! through [`Home`], and how a device asking is told to a person through [`Home::asked`].
//!
//! **One process holds the session.** A refresh credential works once: presenting a spent one
//! signs the host out (docs/design/27-remote-r2.md §3). So whatever approves, revokes or pairs has
//! to go through the process that holds [`Remote`], never hold a copy of the credential.
//!
//! **Who lets a device in is this computer's setting** ([`asks_first`]). Asking first, a person
//! does: [`answer`] carries their answer to the server, and what calls it is the window, or the
//! operator at a headless host's own terminal. Otherwise a device of this account that asks is
//! let in here, with everything, and the person is told ([`Home::let_in`]). Nothing an agent is
//! given answers a device or changes the setting.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use remote_client::{Client, ClientError, Session};
use remote_proto::account::{Credentials, Secret, ServerDescription};
use remote_proto::pairing::{
    GrantDecision, GrantState, GrantSummary, HostRegistration, OFFER_TTL_MS,
};
use remote_proto::relay::HostNotice;
use remote_proto::{DeviceId, ErrorCode, GrantId, HostId, ProjectGrant, ProjectId, Scope};
use yardsort_core::remote::host::{self, refresh_entry, CredentialStore};
use yardsort_core::remote::serve::Context;
use yardsort_core::settings::{LeftHost, RemoteSettings, SettingsFile};
use yardsort_core::store::{RemoteHostRow, Store};

use crate::sync::Syncer;
use crate::{Access, AccessError, AccessFuture, Connector, Serving, Status};

/// What viewing gives: everything a device can read, nothing it can type.
pub const VIEW: [Scope; 5] = [
    Scope::WorkspaceRead,
    Scope::ActivityRead,
    Scope::MemoryRead,
    Scope::TerminalRead,
    Scope::WorkflowRead,
];

/// Where a host keeps what it is: its records, its settings and its credential, and what a
/// device's channel answers from.
pub trait Home: Send + Sync + 'static {
    /// The session and the link, kept for as long as the process runs.
    fn remote(&self) -> &Remote;
    fn store(&self) -> &Store;
    fn settings(&self) -> &SettingsFile;
    /// Where the host's refresh credential is kept.
    fn credentials(&self) -> Result<Box<dyn CredentialStore>>;
    /// Run `f` with what a channel answers from. Blocking: called on a channel's own thread.
    fn serve(&self, f: &mut dyn FnMut(&Context<'_>));
    /// A device asks to be let in, and the server has it waiting: tell the person here. Never
    /// answers it.
    fn asked(&self, request: Request);
    /// A device of this account was let in without asking: tell the person here, which is how
    /// one that is not theirs is seen.
    fn let_in(&self, _device: LetIn) {}
    /// A device joined the account, left it, or was signed out.
    fn devices_changed(&self) {}
    /// The link is being kept from here on: at start, or as this computer is signed in or shared.
    fn link_kept(&self) {}
    /// Sync changed something a person sees here: a project stopped syncing, an op was refused,
    /// a pass failed or recovered.
    fn synced(&self) {}
}

/// The host's session with its server, and the link to the server's relay.
#[derive(Default)]
pub struct Remote {
    pub(crate) session: tokio::sync::Mutex<Option<Session>>,
    connector: Mutex<Option<Connector>>,
    /// Hands queued phone notices to the server. One for the life of the process.
    notices: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// The sync loop, while the link is kept.
    sync: Mutex<Option<Syncer>>,
    /// Held by a sync pass, and by linking and stopping, so that one never runs while another
    /// has a request out: a stop must not forget a project whose create is on its way.
    sync_turn: tokio::sync::Mutex<()>,
    /// Held while a device is answered and kept here, and while the devices here are brought in
    /// line with the server's list: a list from before the answer would take the device off
    /// again. A device that signs in brings both at once.
    grants_turn: tokio::sync::Mutex<()>,
}

impl Remote {
    pub(crate) fn syncer(&self) -> std::sync::MutexGuard<'_, Option<Syncer>> {
        self.sync
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) async fn sync_turn(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.sync_turn.lock().await
    }
}

/// Why something failed: a stable code, and words for a person. Signed out at the server is
/// `remote_signed_out`. In the host's own words ([`Failure::signed_out`]) it says why but not what
/// to do, which is each program's own; in the server's, which [`failed`] passes on, it already
/// says "Sign in again."
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
    /// The words say why, and leave what to do to the program showing them.
    says_only_why: bool,
}

impl Failure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            says_only_why: false,
        }
    }

    /// Signed out at the server, in the host's own words.
    pub fn signed_out(why: impl Into<String>) -> Self {
        Self {
            says_only_why: true,
            ..Self::new(SIGNED_OUT, why)
        }
    }

    pub fn is_signed_out(&self) -> bool {
        self.code == SIGNED_OUT
    }

    /// Signed out, in words that leave out where to sign in again: the program showing them adds
    /// its own.
    pub fn needs_where_to_sign_in(&self) -> bool {
        self.is_signed_out() && self.says_only_why
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

pub const SIGNED_OUT: &str = "remote_signed_out";

pub type Result<T> = std::result::Result<T, Failure>;

/// A device that redeemed this host's code and waits for an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub grant_id: String,
    pub device_name: String,
    /// It asked to type into terminals, not only watch.
    pub wants_control: bool,
    /// It asked to read or decide a workflow.
    pub wants_workflows: bool,
    pub expires_in_ms: u32,
}

/// A device this host let in by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LetIn {
    pub grant_id: String,
    pub device_id: String,
    pub device_name: String,
}

/// The host's person's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Deny,
    Allow {
        /// Typing into terminals too, if the device asked for it.
        control: bool,
        /// Approving or answering workflows, if the device asked for it.
        workflows: bool,
        /// Only these projects; all of them when absent.
        projects: Option<Vec<String>>,
    },
}

/// What an allow gives: viewing, typing when chosen, and workflow decisions when chosen.
/// Never more than the device asked for. Viewing includes reading workflow runs.
pub fn scopes_for(asked: &BTreeSet<Scope>, control: bool, workflows: bool) -> BTreeSet<Scope> {
    let mut offered: BTreeSet<Scope> = VIEW.into();
    if control {
        offered.insert(Scope::TerminalControl);
    }
    if workflows {
        offered.insert(Scope::WorkflowDecide);
    }
    asked.intersection(&offered).copied().collect()
}

/// A pairing offer: the code to type, and the link a QR code holds, good once until it lapses.
#[derive(Debug, Clone)]
pub struct Offer {
    pub code: String,
    /// `yardsort://pair?server=…&secret=…`.
    pub link: String,
    pub expires_in_ms: u32,
}

pub fn failed(error: ClientError) -> Failure {
    let code = match error.code() {
        Some(ErrorCode::Unauthenticated) => SIGNED_OUT,
        Some(ErrorCode::RateLimited) => "remote_rate_limited",
        Some(_) => "remote_refused",
        None => match error {
            ClientError::Invalid(_) => "remote_address",
            ClientError::TimedOut => "remote_timed_out",
            ClientError::NotKept(_) => "remote_credentials",
            _ => "remote_unreachable",
        },
    };
    Failure::new(code, error.to_string())
}

/// A request made with this computer's own credential. Refused, it was signed out at the server;
/// the server's own words ("Sign in again.") are for any client.
pub fn refused_here(error: ClientError) -> Failure {
    if error.account_deleted() {
        Failure::signed_out(crate::ACCOUNT_DELETED)
    } else if error.code() == Some(ErrorCode::Unauthenticated) {
        Failure::signed_out("This computer was signed out at the server.")
    } else {
        failed(error)
    }
}

fn store_failed(error: impl std::fmt::Display) -> Failure {
    Failure::new("remote_store", error.to_string())
}

pub(crate) fn keep_refresh(
    home: &impl Home,
    device: &str,
    refresh: &Secret,
) -> std::result::Result<(), String> {
    home.credentials()
        .map_err(|e| e.message)?
        .set(&refresh_entry(device), refresh)
}

pub(crate) fn forget_refresh(home: &impl Home, device: &str) -> std::result::Result<(), String> {
    home.credentials()
        .map_err(|e| e.message)?
        .delete(&refresh_entry(device))
}

/// An access credential, keeping any new refresh credential under the session's device.
pub(crate) async fn access(home: &impl Home, session: &mut Session) -> Result<Secret> {
    let device = session.device.clone();
    session
        .access(|refresh| keep_refresh(home, device.as_str(), refresh))
        .await
        .map_err(refused_here)
}

/// Keep a link to the relay, when Remote is on: at start, and once it is turned on. Needs a
/// Tokio runtime: call it from async code.
pub fn connect<H: Home>(home: &Arc<H>) {
    let Ok(Some(row)) = home.store().remote_host() else {
        return;
    };
    let Ok(host) = HostId::new(row.host_id) else {
        return;
    };
    let connector = Connector::start(
        host,
        Arc::new(HomeAccess(home.clone())),
        Arc::new(HomeServing(home.clone())),
    );
    if tokio::runtime::Handle::try_current().is_ok() {
        let mut notices = home
            .remote()
            .notices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if notices.is_none() {
            let home = Arc::clone(home);
            *notices = Some(tokio::spawn(async move {
                loop {
                    flush_notices(home.as_ref()).await;
                    tokio::time::sleep(std::time::Duration::from_secs(20)).await;
                }
            }));
        }
        let mut syncer = home.remote().syncer();
        if syncer.is_none() {
            *syncer = Some(Syncer::start(Arc::clone(home)));
        }
    }
    // An earlier one stops as it is dropped.
    let earlier = match home.remote().connector.lock() {
        Ok(mut slot) => slot.replace(connector),
        Err(_) => None,
    };
    drop(earlier);
    home.link_kept();
}

/// Hand the local outbox to the server. A notice the server refuses for good is dropped.
/// One the server cannot be reached for stays queued, and the rest of the batch waits.
async fn flush_notices(home: &impl Home) {
    if home.store().remote_host().ok().flatten().is_none() {
        return;
    }
    // Agents that finished and that nobody has looked at since the last look here.
    let _ = yardsort_core::notify::agents_finished(home.store(), yardsort_core::store::now_ms());
    let pending = match yardsort_core::notify::pending(home.store(), yardsort_core::store::now_ms())
    {
        Ok(pending) => pending,
        Err(_) => return,
    };
    if pending.is_empty() {
        return;
    }
    let (client, access) = {
        let mut slot = home.remote().session.lock().await;
        let Some(session) = slot.as_mut() else {
            return;
        };
        let device = session.device.clone();
        let access = match session
            .access(|refresh| keep_refresh(home, device.as_str(), refresh))
            .await
        {
            Ok(access) => access,
            Err(_) => return,
        };
        (session.client.clone(), access)
    };
    for notice in pending {
        let Some(category) =
            serde_json::from_value(serde_json::Value::String(notice.category)).ok()
        else {
            let _ = yardsort_core::notify::settle(home.store(), &notice.event_key, false);
            continue;
        };
        let submission = remote_proto::notify::NoticeSubmission {
            event_key: notice.event_key.clone(),
            category,
            kind: notice.kind,
            run_id: notice.run_id.clone(),
            step_id: notice.step_id.clone(),
            workspace_id: notice.workspace_id.clone(),
            terminal_id: notice.terminal_id.clone(),
        };
        match client.submit_notice(&access, &submission).await {
            Ok(_) => {
                let _ = yardsort_core::notify::settle(home.store(), &notice.event_key, true);
            }
            Err(ClientError::Remote(error))
                if error.code == ErrorCode::InvalidRequest
                    && (submission.run_id.is_some() || submission.workspace_id.is_some()) =>
            {
                // An older server refuses the subject fields. Send the notice without them.
                let bare = remote_proto::notify::NoticeSubmission {
                    run_id: None,
                    step_id: None,
                    workspace_id: None,
                    terminal_id: None,
                    ..submission
                };
                match client.submit_notice(&access, &bare).await {
                    Ok(_) => {
                        let _ =
                            yardsort_core::notify::settle(home.store(), &notice.event_key, true);
                    }
                    Err(ClientError::Remote(error))
                        if matches!(
                            error.code,
                            ErrorCode::InvalidRequest | ErrorCode::Forbidden | ErrorCode::NotFound
                        ) =>
                    {
                        let _ =
                            yardsort_core::notify::settle(home.store(), &notice.event_key, false);
                    }
                    Err(_) => break,
                }
            }
            Err(ClientError::Remote(error))
                if matches!(
                    error.code,
                    ErrorCode::InvalidRequest | ErrorCode::Forbidden | ErrorCode::NotFound
                ) =>
            {
                let _ = yardsort_core::notify::settle(home.store(), &notice.event_key, false);
            }
            Err(_) => break,
        }
    }
}

/// Close the link, and with it every device's channel.
pub async fn disconnect(home: &impl Home) {
    let connector = home
        .remote()
        .connector
        .lock()
        .ok()
        .and_then(|mut c| c.take());
    if let Some(connector) = connector {
        connector.stop().await;
    }
    let syncer = home.remote().syncer().take();
    if let Some(syncer) = syncer {
        syncer.stop().await;
    }
}

/// [`disconnect`], and leave the sign-in to the next process: a refresh under way is finished and
/// its answer stored first. A refresh credential works once, so one cut short would leave the next
/// process a spent one.
pub async fn let_go(home: &impl Home) {
    disconnect(home).await;
    let _finished = home.remote().session.lock().await;
    let notices = home
        .remote()
        .notices
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(notices) = notices {
        notices.abort();
    }
}

/// Where the link stands; `None` when it is not kept.
pub fn link(home: &impl Home) -> Option<Status> {
    home.remote()
        .connector
        .lock()
        .ok()
        .and_then(|c| c.as_ref().map(Connector::status))
}

/// Close at once every channel whose grant is gone here.
pub fn recheck(home: &impl Home) {
    if let Some(connector) = home
        .remote()
        .connector
        .lock()
        .ok()
        .as_deref()
        .and_then(Option::as_ref)
    {
        connector.recheck();
    }
}

/// The host's access credential, from its session with the server.
struct HomeAccess<H>(Arc<H>);

impl<H: Home> Access for HomeAccess<H> {
    fn access(&self) -> AccessFuture<'_> {
        let home = self.0.clone();
        // On a task of its own, so that a link told to stop does not cut a refresh short: the
        // server has spent the old credential by then, and the new one must still be stored.
        let asking = tokio::spawn(async move {
            let home = home.as_ref();
            let row = home
                .store()
                .remote_host()
                .map_err(|e| AccessError::Unavailable(e.to_string()))?
                .ok_or_else(|| AccessError::SignedOut("Remote is off.".into()))?;
            let mut session = home.remote().session.lock().await;
            let session = ensure(home, &mut session, &row)
                .await
                .map_err(access_error)?;
            let secret = access(home, session).await.map_err(access_error)?;
            Ok((session.client.clone(), secret))
        });
        Box::pin(async move {
            asking
                .await
                .unwrap_or_else(|e| Err(AccessError::Unavailable(e.to_string())))
        })
    }
}

fn access_error(failure: Failure) -> AccessError {
    if failure.is_signed_out() {
        AccessError::SignedOut(failure.message)
    } else {
        AccessError::Unavailable(failure.message)
    }
}

struct HomeServing<H>(Arc<H>);

impl<H: Home> Serving for HomeServing<H> {
    fn with(&self, f: &mut dyn FnMut(&Context<'_>)) {
        self.0.serve(f);
    }

    fn linked(&self) {
        let home = self.0.clone();
        tokio::spawn(async move {
            if let Err(error) = catch_up(home.as_ref()).await {
                crate::log::note(&format!("remote: who asked meanwhile: {}", error.message));
            }
        });
    }

    fn told(&self, notice: HostNotice) {
        let home = self.0.clone();
        // On the link's own task, which must not wait on the server.
        match notice {
            HostNotice::SyncChanged => crate::sync::wake(home.as_ref()),
            HostNotice::PairingRequested { grant } => {
                tokio::spawn(async move {
                    if let Err(error) = hear(home.as_ref(), &grant).await {
                        crate::log::note(&format!("remote: a pairing request: {}", error.message));
                    }
                });
            }
            HostNotice::DevicesChanged => {
                home.devices_changed();
                tokio::spawn(async move {
                    // One signed out is taken off the list here, and its channel closed. One
                    // that joined asks for itself.
                    match requests(home.as_ref()).await {
                        Ok(_) => recheck(home.as_ref()),
                        Err(error) => crate::log::note(&format!(
                            "remote: the account's devices: {}",
                            error.message
                        )),
                    }
                });
            }
            HostNotice::Unknown => {}
        }
    }
}

/// What was missed while the link was down: devices that are gone, and ones that asked.
async fn catch_up(home: &impl Home) -> Result<()> {
    let waiting = requests(home).await?;
    recheck(home);
    for request in waiting {
        if let Ok(grant) = GrantId::new(request.grant_id) {
            hear(home, &grant).await?;
        }
    }
    Ok(())
}

/// How long to wait before each try at a device's request: the relay tells of it once, and the
/// device waits minutes, so one lost answer must not cost it its turn.
const TRIES: [std::time::Duration; 3] = [
    std::time::Duration::ZERO,
    std::time::Duration::from_secs(2),
    std::time::Duration::from_secs(10),
];

async fn hear(home: &impl Home, grant: &GrantId) -> Result<()> {
    let mut last = Ok(());
    for wait in TRIES {
        tokio::time::sleep(wait).await;
        last = asked(home, grant).await;
        match &last {
            Err(error) if !error.is_signed_out() => {}
            _ => break,
        }
    }
    last
}

/// The relay said `grant` asks: let it in, or tell the person here, if the server has it waiting.
/// The notice is only a hint; what is acted on is what the server answers this host.
async fn asked(home: &impl Home, grant: &GrantId) -> Result<()> {
    let row = enabled(home)?;
    let waiting = host_grants(home, &row)
        .await?
        .into_iter()
        .find(|g| g.id == *grant && g.state == GrantState::Pending);
    let Some(waiting) = waiting else {
        return Ok(());
    };
    if asks_first(home) {
        home.asked(request(waiting));
        return Ok(());
    }
    let_in(home, &row, &waiting).await
}

/// Whether a new device waits for a person here. Read each time, from what is set now.
pub fn asks_first(home: &impl Home) -> bool {
    home.settings().get().remote.asks_first()
}

/// Set whether a new device waits for a person here. Turned off, those waiting now are let in.
/// The devices already let in stay as they are, either way.
pub async fn set_ask_first(home: &impl Home, ask: bool) -> Result<()> {
    home.settings()
        .update(|s| s.remote.ask_first = Some(ask))
        .map_err(|e| Failure::new("remote_settings", format!("Could not be saved: {e}")))?;
    let Ok(row) = enabled(home) else {
        return Ok(());
    };
    if ask {
        return Ok(());
    }
    for waiting in host_grants(home, &row).await? {
        if waiting.state == GrantState::Pending {
            let_in(home, &row, &waiting).await?;
        }
    }
    Ok(())
}

/// Give a device of this account everything it asked for that a host gives, on every project, and
/// tell the person here.
async fn let_in(home: &impl Home, row: &RemoteHostRow, asked: &GrantSummary) -> Result<()> {
    let decision = GrantDecision {
        scopes: scopes_for(&asked.requested, true, true),
        projects: ProjectGrant::All,
    };
    if decision.scopes.is_empty() {
        return Err(Failure::new(
            "remote_refused",
            format!(
                "{} asked for nothing this computer gives.",
                asked.device_name
            ),
        ));
    }
    decide(home, row, asked, Some(&decision)).await?;
    crate::log::note(&format!(
        "remote: let in device {} of this account",
        asked.device
    ));
    home.let_in(LetIn {
        grant_id: asked.id.to_string(),
        device_id: asked.device.to_string(),
        device_name: asked.device_name.clone(),
    });
    Ok(())
}

fn request(grant: GrantSummary) -> Request {
    Request {
        wants_control: grant.requested.contains(&Scope::TerminalControl),
        wants_workflows: grant.requested.contains(&Scope::WorkflowRead)
            || grant.requested.contains(&Scope::WorkflowDecide),
        grant_id: grant.id.to_string(),
        device_name: grant.device_name,
        expires_in_ms: grant
            .expires_in_ms
            .unwrap_or_default()
            .min(OFFER_TTL_MS as u64) as u32,
    }
}

/// Before signing in as `name` at `server_url`: the name checked, so one the server would refuse
/// leaves no device behind, and the server asked who it is.
pub async fn prepare(server_url: &str, name: &str) -> Result<(Client, ServerDescription)> {
    HostRegistration {
        host: None,
        name: name.to_owned(),
    }
    .validate()
    .map_err(|e| Failure::new("remote_name", e.message))?;
    let client = Client::new(server_url).map_err(failed)?;
    let server = client.describe().await.map_err(failed)?;
    Ok((client, server))
}

/// Signed in as `signed_in` at `server`: register this computer as a host there, as the host it
/// already was if it was one, and keep it. The link to the relay is the caller's to start
/// ([`connect`]): a program that only signs in, and leaves serving to another, does not.
pub async fn enable<H: Home>(
    home: &Arc<H>,
    client: Client,
    server: &ServerDescription,
    name: &str,
    signed_in: Credentials,
) -> Result<RemoteHostRow> {
    // Kept before anything else: from here on, it is the only way back in.
    keep_refresh(home.as_ref(), signed_in.device.as_str(), &signed_in.refresh)
        .map_err(|e| Failure::new("remote_credentials", e))?;
    let email = signed_in.email.clone();
    let mut session = Session::new(client.clone(), signed_in);
    let access = access(home.as_ref(), &mut session).await?;

    let earlier = home.store().remote_host().map_err(store_failed)?;
    let new = earlier.is_none();
    let left = home.settings().get().remote.left_host;
    let was = host_before(earlier.as_ref(), left.as_ref(), server.server.as_str());
    let again = was.as_ref().map(|w| w.host.clone());
    let registration = |host| HostRegistration {
        host,
        name: name.to_owned(),
    };
    let registered = match client
        .register_host(&access, &registration(again.clone()))
        .await
    {
        // The host was removed meanwhile, from here or elsewhere: start over as a new one.
        Err(e) if again.is_some() && e.code() == Some(ErrorCode::NotFound) => {
            client.register_host(&access, &registration(None)).await
        }
        other => other,
    };
    let registered = match registered {
        Ok(registered) => registered,
        Err(error) => {
            // Signed in, but not a host: sign that device out again rather than leave it.
            let _ = client.revoke_device(&access, &session.device).await;
            let _ = forget_refresh(home.as_ref(), session.device.as_str());
            return Err(failed(error));
        }
    };
    if let Some(was) = &was {
        // The device this computer was signed in as before is signed out: it has no use now.
        if was.device != session.device {
            let _ = client.revoke_device(&access, &was.device).await;
        }
        // Turned off, it let its devices go, though the server could not be told then.
        if was.turned_off && was.host == registered.id {
            if let Ok(page) = client.host_grants(&access, &was.host).await {
                for grant in page.grants {
                    let _ = client.revoke_grant(&access, &grant.id).await;
                }
            }
        }
    }
    let row = RemoteHostRow {
        server_url: client.address().as_str().trim_end_matches('/').to_owned(),
        server_id: server.server.to_string(),
        host_id: registered.id.to_string(),
        device_id: session.device.to_string(),
        name: registered.name,
        enabled_at: now_ms(),
        email,
    };
    home.store().set_remote_host(&row).map_err(store_failed)?;
    if let Some(earlier) = earlier.filter(|h| h.device_id != row.device_id) {
        let _ = forget_refresh(home.as_ref(), &earlier.device_id);
    }
    // Only a convenience for next time: Remote is on whether or not it could be written.
    let _ = home.settings().update(|s| {
        s.remote = RemoteSettings {
            server_url: Some(row.server_url.clone()),
            name: Some(row.name.clone()),
            left_host: None,
            // Where clones go is this computer's choice, whichever server it is a host at.
            projects_dir: s.remote.projects_dir.take(),
            // A new sign-in lets the account's devices in. Whatever was chosen here stays, and a
            // computer that was signed in from before there was a choice goes on asking.
            ask_first: s.remote.ask_first.or(new.then_some(false)),
            stay_reachable: s.remote.stay_reachable,
        }
    });
    *home.remote().session.lock().await = Some(session);
    Ok(row)
}

/// Turn Remote off: remove this host at the server and sign its device out there, then forget
/// both here. Done here even when the server cannot be reached, which the error then says.
pub async fn disable(home: &impl Home) -> Result<()> {
    let Some(row) = home.store().remote_host().map_err(store_failed)? else {
        return Ok(());
    };
    // Every device is let go of first: nothing comes through while Remote goes off.
    disconnect(home).await;
    let at_server = async {
        let mut session = home.remote().session.lock().await;
        let session = ensure(home, &mut session, &row).await?;
        let access = access(home, session).await?;
        let host = HostId::new(row.host_id.clone()).map_err(store_failed)?;
        session
            .client
            .remove_host(&access, &host)
            .await
            .map_err(refused_here)?;
        session
            .client
            .revoke_device(&access, &session.device)
            .await
            .map_err(refused_here)
    }
    .await;
    *home.remote().session.lock().await = None;
    home.store().forget_remote_host().map_err(store_failed)?;
    forget_refresh(home, &row.device_id).map_err(|e| Failure::new("remote_credentials", e))?;
    // Not removed there, so remembered here: turned on again, it picks up where this leaves it.
    let left = at_server.is_err().then(|| LeftHost {
        server_id: row.server_id.clone(),
        host_id: row.host_id.clone(),
        device_id: row.device_id.clone(),
    });
    let _ = home.settings().update(|s| s.remote.left_host = left);
    if let Err(error) = at_server {
        // Signed out at the server, there is nothing to tell anyone: it is off, and that is all.
        if !error.is_signed_out() {
            return Err(Failure::new(
                "remote_off_here_only",
                format!(
                    "This computer is signed out, but the server could not be told: {}. \
                     Sign this computer out from another device if it still shows there.",
                    error.message
                ),
            ));
        }
    }
    Ok(())
}

/// Make a pairing offer: a code to type, and a link for a QR code, good once for five minutes.
pub async fn pair(home: &impl Home) -> Result<Offer> {
    let row = enabled(home)?;
    let mut session = home.remote().session.lock().await;
    let session = ensure(home, &mut session, &row).await?;
    let access = access(home, session).await?;
    let host = HostId::new(row.host_id.clone()).map_err(store_failed)?;
    let offer = session
        .client
        .offer(&access, &host)
        .await
        .map_err(refused_here)?;
    let mut link = url::Url::parse("yardsort://pair").map_err(store_failed)?;
    link.query_pairs_mut()
        .append_pair("server", &row.server_url)
        .append_pair("secret", offer.secret.expose());
    Ok(Offer {
        code: offer.code.expose().to_owned(),
        link: link.into(),
        expires_in_ms: offer.expires_in_ms.min(OFFER_TTL_MS as u64) as u32,
    })
}

/// Devices waiting for an answer, once the devices let in here have been brought in line with the
/// server's word on which are still in force. The server can take a device off this host's list,
/// never put one on it.
pub async fn requests(home: &impl Home) -> Result<Vec<Request>> {
    let row = enabled(home)?;
    let _turn = home.remote().grants_turn.lock().await;
    let grants = host_grants(home, &row).await?;
    let in_force: Vec<String> = grants
        .iter()
        .filter(|g| g.state == GrantState::Approved)
        .map(|g| g.id.to_string())
        .collect();
    home.store()
        .retain_remote_grants(&in_force)
        .map_err(store_failed)?;
    Ok(grants
        .into_iter()
        .filter(|g| g.state == GrantState::Pending)
        .map(request)
        .collect())
}

/// Answer a device that asked to be let in. Allowing gives it what it asked for that viewing
/// (and, with `control`, typing) covers, on the projects chosen; never more than it asked for.
pub async fn answer(home: &impl Home, grant_id: String, answer: Answer) -> Result<()> {
    let row = enabled(home)?;
    let id =
        GrantId::new(grant_id).map_err(|_| Failure::new("remote_refused", "No such request."))?;
    let asked = host_grants(home, &row)
        .await?
        .into_iter()
        .find(|g| g.id == id && g.state == GrantState::Pending)
        .ok_or_else(|| {
            Failure::new(
                "remote_refused",
                "That device is no longer waiting. Show a new code to pair it.",
            )
        })?;
    let decision = match answer {
        Answer::Deny => None,
        Answer::Allow {
            control,
            workflows,
            projects,
        } => {
            let scopes = scopes_for(&asked.requested, control, workflows);
            if scopes.is_empty() {
                return Err(Failure::new(
                    "remote_refused",
                    "That device asked for nothing this computer gives.",
                ));
            }
            let projects = match projects {
                None => ProjectGrant::All,
                Some(ids) => ProjectGrant::Only(
                    ids.into_iter()
                        .map(ProjectId::new)
                        .collect::<std::result::Result<_, _>>()
                        .map_err(|_| Failure::new("remote_refused", "Not a project."))?,
                ),
            };
            Some(GrantDecision { scopes, projects })
        }
    };
    decide(home, &row, &asked, decision.as_ref()).await
}

/// Tell the server what this host decided about `asked`, and keep here what it gave.
async fn decide(
    home: &impl Home,
    row: &RemoteHostRow,
    asked: &GrantSummary,
    decision: Option<&GrantDecision>,
) -> Result<()> {
    let _turn = home.remote().grants_turn.lock().await;
    let decided = {
        let mut session = home.remote().session.lock().await;
        let session = ensure(home, &mut session, row).await?;
        let access = access(home, session).await?;
        session
            .client
            .decide(&access, &asked.id, decision)
            .await
            .map_err(refused_here)?
    };
    if let (Some(decision), GrantState::Approved) = (decision, decided.state) {
        // What was chosen here, as it was chosen: the server's copy is not trusted for what it
        // says was given.
        host::keep_approved_with_kind(
            home.store(),
            &decided.id,
            &decided.device,
            &decided.device_name,
            &decision.scopes,
            &decision.projects,
            now_ms(),
            asked.device_kind,
        )
        .map_err(store_failed)?;
    }
    Ok(())
}

/// Take a device's grant away. Refused here at once; the server is told too.
pub async fn revoke(home: &impl Home, grant_id: String) -> Result<()> {
    let row = enabled(home)?;
    home.store()
        .drop_remote_grant(&grant_id)
        .map_err(store_failed)?;
    // Its channel closes now, not at the next check.
    recheck(home);
    let id =
        GrantId::new(grant_id).map_err(|_| Failure::new("remote_refused", "No such device."))?;
    let mut session = home.remote().session.lock().await;
    let session = ensure(home, &mut session, &row).await?;
    let access = access(home, session).await?;
    session
        .client
        .revoke_grant(&access, &id)
        .await
        .map_err(refused_here)
}

/// Forget this computer's account here, once the server has deleted it: the link closes, and
/// its row and credential go. Nothing is remembered for signing in again, since the host it was
/// is gone too. Local work is untouched.
pub(crate) async fn forget(home: &impl Home, row: &RemoteHostRow) -> Result<()> {
    disconnect(home).await;
    *home.remote().session.lock().await = None;
    home.store().forget_remote_host().map_err(store_failed)?;
    forget_refresh(home, &row.device_id).map_err(|e| Failure::new("remote_credentials", e))?;
    let _ = home.settings().update(|s| s.remote.left_host = None);
    Ok(())
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// The host's client, and an access credential from its session.
pub(crate) async fn client(home: &impl Home, row: &RemoteHostRow) -> Result<(Client, Secret)> {
    let mut session = home.remote().session.lock().await;
    let session = ensure(home, &mut session, row).await?;
    let access = access(home, session).await?;
    Ok((session.client.clone(), access))
}

/// This computer as a host, or why Remote is off.
pub fn enabled(home: &impl Home) -> Result<RemoteHostRow> {
    home.store()
        .remote_host()
        .map_err(store_failed)?
        .ok_or_else(|| Failure::new("remote_off", "Remote is off on this computer."))
}

async fn host_grants(home: &impl Home, row: &RemoteHostRow) -> Result<Vec<GrantSummary>> {
    let mut session = home.remote().session.lock().await;
    let session = ensure(home, &mut session, row).await?;
    let access = access(home, session).await?;
    let host = HostId::new(row.host_id.clone()).map_err(store_failed)?;
    Ok(session
        .client
        .host_grants(&access, &host)
        .await
        .map_err(refused_here)?
        .grants)
}

/// The host this computer already is at a server, about to be signed in to.
#[derive(Debug, PartialEq, Eq)]
struct HostBefore {
    host: HostId,
    device: DeviceId,
    /// Turned off since, so its devices were let go here, whatever the server still has.
    turned_off: bool,
}

fn host_before(
    earlier: Option<&RemoteHostRow>,
    left: Option<&LeftHost>,
    server: &str,
) -> Option<HostBefore> {
    let was = |host: &str, device: &str, turned_off| {
        Some(HostBefore {
            host: HostId::new(host.to_owned()).ok()?,
            device: DeviceId::new(device.to_owned()).ok()?,
            turned_off,
        })
    };
    match (earlier, left) {
        (Some(on), _) if on.server_id == server => was(&on.host_id, &on.device_id, false),
        (None, Some(left)) if left.server_id == server => was(&left.host_id, &left.device_id, true),
        _ => None,
    }
}

/// The session, resumed from the kept refresh credential after a restart.
pub(crate) async fn ensure<'a>(
    home: &impl Home,
    slot: &'a mut Option<Session>,
    row: &RemoteHostRow,
) -> Result<&'a mut Session> {
    if slot.is_none() {
        let refresh = home
            .credentials()?
            .get(&refresh_entry(&row.device_id))
            .map_err(|e| Failure::new("remote_credentials", e))?
            .ok_or_else(|| Failure::signed_out("This computer's sign-in is missing."))?;
        let client = Client::new(&row.server_url).map_err(failed)?;
        let session = Session::resume(client, &refresh)
            .await
            .map_err(refused_here)?;
        let session = slot.insert(session);
        // The kept one is spent now. Should this fail, the session carries on with the new one
        // until the process ends, and the error says why the next start will be signed out.
        keep_refresh(home, &row.device_id, session.refresh_credential())
            .map_err(|e| Failure::new("remote_credentials", e))?;
        return Ok(session);
    }
    Ok(slot.as_mut().expect("just filled"))
}

#[cfg(test)]
mod tests {
    use remote_proto::RemoteError;

    use super::*;

    const HOST: &str = "7f3c1a2b-0d4e-4f5a-8b6c-1d2e3f4a5b6c";
    const DEVICE: &str = "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d";

    fn on_at(server: &str) -> RemoteHostRow {
        RemoteHostRow {
            server_url: "https://remote.example.com".into(),
            server_id: server.into(),
            host_id: HOST.into(),
            device_id: DEVICE.into(),
            name: "Workstation".into(),
            enabled_at: 1,
            email: None,
        }
    }

    fn left_at(server: &str) -> LeftHost {
        LeftHost {
            server_id: server.into(),
            host_id: HOST.into(),
            device_id: DEVICE.into(),
        }
    }

    /// Signed in again at the same server, a computer is the host it was: a second one beside it
    /// would mean pairing again, and an entry on the phone that never comes back.
    #[test]
    fn signing_in_again_is_the_same_host_and_its_devices_stay_only_if_it_stayed_on() {
        let host = HostId::new(HOST.to_owned()).unwrap();
        let device = DeviceId::new(DEVICE.to_owned()).unwrap();
        let before = |turned_off| {
            Some(HostBefore {
                host: host.clone(),
                device: device.clone(),
                turned_off,
            })
        };
        // Still on, and signed out: it keeps its devices.
        assert_eq!(host_before(Some(&on_at("srv")), None, "srv"), before(false));
        // Turned off with the server not told: the same host, with its devices let go.
        assert_eq!(
            host_before(None, Some(&left_at("srv")), "srv"),
            before(true)
        );
        // Still on says more than what was left behind.
        assert_eq!(
            host_before(Some(&on_at("srv")), Some(&left_at("srv")), "srv"),
            before(false)
        );
        // Another server has never heard of it.
        assert_eq!(host_before(Some(&on_at("srv")), None, "other"), None);
        assert_eq!(host_before(None, Some(&left_at("srv")), "other"), None);
        assert_eq!(host_before(None, None, "srv"), None);
    }

    #[test]
    fn a_refusal_of_this_computers_credential_says_it_was_signed_out() {
        let refused = |code| ClientError::Remote(RemoteError::new(code, "Sign in again."));
        let failure = refused_here(refused(ErrorCode::Unauthenticated));
        assert!(failure.is_signed_out());
        assert!(failure.needs_where_to_sign_in());
        assert_eq!(
            failure.message,
            "This computer was signed out at the server."
        );
        // The link's own line is the reason, with nothing added.
        assert!(matches!(
            access_error(failure),
            AccessError::SignedOut(why) if why == "This computer was signed out at the server."
        ));
        assert_eq!(
            refused_here(refused(ErrorCode::NotFound)).code,
            "remote_refused"
        );
        // The server's own refusal already says what to do.
        let theirs = failed(refused(ErrorCode::Unauthenticated));
        assert!(theirs.is_signed_out());
        assert!(!theirs.needs_where_to_sign_in());
    }

    #[test]
    fn an_account_deleted_elsewhere_says_so_and_that_this_computer_keeps_everything() {
        let deleted = ClientError::Remote(
            RemoteError::new(ErrorCode::Unauthenticated, "Gone.")
                .because(remote_proto::ErrorReason::AccountDeleted),
        );
        let failure = refused_here(deleted);
        assert!(failure.is_signed_out() && failure.needs_where_to_sign_in());
        assert!(
            failure.message.contains("account was deleted"),
            "{}",
            failure.message
        );
        assert!(failure
            .message
            .contains("Everything on this computer is still here"));
    }

    #[test]
    fn the_link_stops_saying_the_account_was_deleted() {
        let deleted = ClientError::Remote(
            RemoteError::new(ErrorCode::Unauthenticated, "Gone.")
                .because(remote_proto::ErrorReason::AccountDeleted),
        );
        assert!(matches!(
            AccessError::from(deleted),
            AccessError::SignedOut(why) if why == crate::ACCOUNT_DELETED
        ));
        let refused = ClientError::Remote(RemoteError::new(ErrorCode::Unauthenticated, "No."));
        assert!(matches!(
            AccessError::from(refused),
            AccessError::SignedOut(why) if why == "This computer was signed out at the server."
        ));
    }

    #[test]
    fn watching_does_not_grant_a_decision_unless_the_person_says_so() {
        let asked: BTreeSet<Scope> = [
            Scope::WorkspaceRead,
            Scope::WorkflowRead,
            Scope::WorkflowDecide,
            Scope::TerminalControl,
        ]
        .into();
        let watch = scopes_for(&asked, false, false);
        assert!(watch.contains(&Scope::WorkflowRead));
        assert!(!watch.contains(&Scope::WorkflowDecide));
        assert!(!watch.contains(&Scope::TerminalControl));
        let deciding = scopes_for(&asked, false, true);
        assert!(deciding.contains(&Scope::WorkflowDecide));
        let silent: BTreeSet<Scope> = [Scope::WorkspaceRead].into();
        assert!(!scopes_for(&silent, true, true).contains(&Scope::WorkflowDecide));
    }
}
