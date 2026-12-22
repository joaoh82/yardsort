//! This computer reaching the account's others: let in by each as a phone is, and showing what
//! each lets it see. See
//! docs/design/35-remote-r4-r5.md §3, "The desktop as a client".
//!
//! **One sign-in, both ways** (docs/design/51-one-sign-in.md). A computer others reach is signed in
//! as a host ([`crate::account`]), and that same session is what reaches from here. One that lets
//! nobody in has no host, and keeps its session here, with its refresh credential under
//! [`refresh_entry`]. [`one`] moves the sign-in between the two, and makes one of the two that
//! versions before had.
//!
//! **It asks every computer on the account, by itself** ([`ASKED`]), and the answer is that
//! computer's: it lets its account's devices in, or has its person say. A no is not asked about
//! again; a code from that computer is the way back in ([`pair`]).
//!
//! **One link per host it may reach**, kept open while the process runs and opened again, waiting
//! longer each time, when it drops. Through each, what the host shows is read again when its
//! activity moves and every [`REREAD_EVERY`], and kept in memory for the window to show,
//! with the link's state: online, connecting, or offline since when. What was last read stays shown
//! while the host is away, said to be from then. Nothing a host sends is written to disk here.
//!
//! **A host's Notifications list is read with the rest** ([`notifications`]), when the host
//! keeps one, and read again as soon as the host says it changed.
//!
//! **A terminal is watched through the same link** ([`terminal`]): attached, attached again after
//! the link drops, and typed into only once its person here takes control. Work is started there
//! through it too ([`start`]), by that host's ids.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub mod look;
pub mod notifications;
pub mod one;
pub mod publish;
pub mod start;
pub mod terminal;

use remote_client::channel::Followed;
use remote_client::{Channel, Client, Session};
use remote_proto::account::{Credentials, Secret, ServerDescription};
use remote_proto::pairing::{
    normalize_code, AccessRequest, GrantState, GrantSummary, HostSummary, OfferKey, PairingRequest,
};
use remote_proto::{
    ActivityEvent, ActivityListParams, ActivitySubscribeParams, DeviceId, ErrorCode,
    HostDescription, HostId, ProjectSummary, Scope, SessionListParams, SessionPage,
    WorkspaceListParams, WorkspaceSummary, MAX_PAGE,
};
use yardsort_core::store::RemoteComputerRow;

use crate::account::{self, failed, now_ms, refused_here, Failure, Home, Result};

/// What this computer asks a host for: all it uses, as a phone asks. The host's person may let it
/// only watch.
pub const ASKED: [Scope; 5] = [
    Scope::WorkspaceRead,
    Scope::ActivityRead,
    Scope::MemoryRead,
    Scope::TerminalRead,
    Scope::TerminalControl,
];
/// How often what a host shows is read again, when its activity has not moved.
pub const REREAD_EVERY: Duration = Duration::from_secs(20);
/// The newest of a host's activity kept to show.
pub const ACTIVITY_SHOWN: usize = 50;
/// The workspaces of a host whose conversations are read, the first on its list.
const WORKSPACES_READ: usize = 50;
/// The grants are asked for again at most this often when the window looks.
const RELIST_EVERY: Duration = Duration::from_secs(10);
/// How often the grants are asked for again while one waits for the host's person: the answer
/// is given there, and nothing tells this computer of it.
pub const WAITING_RELIST: Duration = Duration::from_secs(3);
/// How often they are asked for again otherwise, so one taken back is seen to be.
pub const IDLE_RELIST: Duration = Duration::from_secs(60);
const FIRST_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(15);
/// A link that lasted this long was a good one: the next failure starts the waits over.
const STEADY: Duration = Duration::from_secs(60);

/// Where this computer's client refresh credential is kept: apart from the host's, per device.
pub fn refresh_entry(device: &str) -> String {
    format!("remote-computer-refresh-{}", device.to_ascii_lowercase())
}

/// A computer that reaches others as well as being one ([`Home`]), and how its window hears that
/// something about them changed.
pub trait ComputerHome: Home {
    fn computer(&self) -> &Computer;
    /// Who this is, for a host's list of devices: `yardsort-desktop/0.23.0 (linux)`.
    fn client_name(&self) -> String;
    /// A host's link or what it shows changed, or the list of hosts did.
    fn changed(&self);
    /// What a host's Notifications list holds is not what it was, or the host came or went:
    /// whoever shows the lists together reads them again.
    fn notifications_changed(&self) {}
}

/// The account's other computers, and a link to each this one may reach. The session too, while
/// this computer is not a host.
#[derive(Default)]
pub struct Computer {
    session: tokio::sync::Mutex<Option<Session>>,
    known: Mutex<Known>,
    /// Wakes the task that lists the hosts again ([`relist`]).
    relist: tokio::sync::Notify,
    /// Wakes every link to read what its host shows again: something was started there.
    reread: tokio::sync::Notify,
    lister: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Held while the sign-in moves between reaching only and being reached too ([`one`]).
    moving: tokio::sync::Mutex<()>,
    /// Why there are still two sign-ins here, once that is known.
    two: Mutex<Option<one::Two>>,
}

#[derive(Default)]
struct Known {
    hosts: Vec<Listed>,
    /// Asked by itself since this started. One that nobody answered in time is asked again at
    /// the next start or when a person here says so, and not every few minutes.
    asked: HashSet<HostId>,
    listed_at: Option<Instant>,
    /// Why the hosts could not be listed, when they could not.
    problem: Option<Failure>,
    links: HashMap<HostId, HostLink>,
}

/// Another computer on the account, and this one's access to it: the grant in force, else what
/// was last said to it. `None` for one that has not been asked.
#[derive(Clone)]
struct Listed {
    host: HostSummary,
    grant: Option<GrantSummary>,
}

struct HostLink {
    view: Arc<Mutex<HostView>>,
    /// The channel while it is open, for the terminals watched through it.
    channel: Open,
    task: tokio::task::JoinHandle<()>,
}

/// The channel to a host while it is open, for the terminals watched through it to wait on.
type Open = tokio::sync::watch::Sender<Option<Arc<Channel>>>;

impl Drop for HostLink {
    fn drop(&mut self) {
        self.task.abort();
        // A terminal watched through it holds it too: it closes now, and nothing opens another.
        if let Some(channel) = self.channel.send_replace(None) {
            channel.close();
        }
    }
}

/// How a host's link stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Connecting,
    Online,
    /// Since when, and why, in a few words.
    Offline {
        since_ms: i64,
        why: String,
    },
}

/// A host as this computer last saw it.
#[derive(Debug, Clone)]
pub struct HostView {
    pub link: Link,
    /// What it showed when last read; `None` until it has been read once.
    pub shown: Option<Shown>,
}

/// What a host showed, when it was read.
#[derive(Debug, Clone)]
pub struct Shown {
    pub host: HostDescription,
    pub projects: Vec<ProjectSummary>,
    /// Each workspace, with its conversations and other terminals.
    pub workspaces: Vec<(WorkspaceSummary, SessionPage)>,
    /// The newest first, at most [`ACTIVITY_SHOWN`].
    pub activity: Vec<ActivityEvent>,
    /// Its Notifications list, as much of it as this computer is shown. `None` for a host that
    /// keeps none, an earlier Yardsort, or one that lets this computer see none of it.
    pub notifications: Option<remote_proto::notification::NotificationPage>,
    pub read_at_ms: i64,
}

/// Another computer on this account, by the server's word, with what it shows.
#[derive(Debug, Clone)]
pub struct Paired {
    pub host: HostSummary,
    /// This computer's access to it; `None` when it has not been asked.
    pub grant: Option<GrantSummary>,
    /// For an approved grant: its link and what it last showed.
    pub view: Option<HostView>,
}

/// Signed in at `server` to reach others and not be reached: keep it.
pub async fn sign_in<H: ComputerHome>(
    home: &Arc<H>,
    client: Client,
    server: &ServerDescription,
    name: &str,
    signed_in: Credentials,
) -> Result<RemoteComputerRow> {
    // Kept before anything else: from here on, it is the only way back in.
    keep_refresh(home.as_ref(), signed_in.device.as_str(), &signed_in.refresh)
        .map_err(|e| Failure::new("remote_credentials", e))?;
    let earlier = home.store().remote_computer().map_err(store_failed)?;
    let row = RemoteComputerRow {
        server_url: client.address().as_str().trim_end_matches('/').to_owned(),
        server_id: server.server.to_string(),
        device_id: signed_in.device.to_string(),
        name: name.to_owned(),
        signed_in_at: now_ms(),
        email: signed_in.email.clone(),
    };
    let mut session = Session::new(client.clone(), signed_in);
    if let Some(earlier) = earlier.filter(|e| e.device_id != row.device_id) {
        // The device it was before is of no use now. At the same server, it is signed out there.
        if earlier.server_id == row.server_id {
            if let (Ok(device), Ok(access)) = (
                remote_proto::DeviceId::new(earlier.device_id.clone()),
                access(home.as_ref(), &mut session).await,
            ) {
                let _ = client.revoke_device(&access, &device).await;
            }
        }
        let _ = forget_refresh(home.as_ref(), &earlier.device_id);
    }
    home.store()
        .set_remote_computer(&row)
        .map_err(store_failed)?;
    *home.computer().session.lock().await = Some(session);
    *lock(home.computer()) = Known::default();
    let _ = refresh(home).await;
    relist(home);
    Ok(row)
}

/// Sign this computer's client device out at the server, and forget it here. Done here even
/// when the server cannot be reached, which the error then says.
pub async fn sign_out(home: &impl ComputerHome) -> Result<()> {
    let Some(row) = home.store().remote_computer().map_err(store_failed)? else {
        return Ok(());
    };
    let told = async {
        let mut slot = home.computer().session.lock().await;
        let session = ensure(home, &mut slot, &row).await?;
        let access = access(home, session).await?;
        let client = Client::new(&row.server_url).map_err(failed)?;
        let device = remote_proto::DeviceId::new(row.device_id.clone())
            .map_err(|e| Failure::new("remote_store", e.to_string()))?;
        client.revoke_device(&access, &device).await.map_err(failed)
    }
    .await;
    forget(home, &row).await?;
    told
}

/// Forget the sign-in that only reaches, here alone.
pub(crate) async fn forget(home: &impl ComputerHome, row: &RemoteComputerRow) -> Result<()> {
    *home.computer().session.lock().await = None;
    stop(home);
    let _ = forget_refresh(home, &row.device_id);
    home.store()
        .forget_remote_computer()
        .map_err(store_failed)?;
    home.changed();
    Ok(())
}

/// Reach nothing from here on: this computer is signed out.
pub fn stop(home: &impl ComputerHome) {
    let lister = home
        .computer()
        .lister
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(lister) = lister {
        lister.abort();
    }
    *lock(home.computer()) = Known::default();
}

/// Ask the host whose code this is to let this computer in: the way back into one that refused it
/// or took its access away. The grant waits for that host's answer.
pub async fn pair<H: ComputerHome>(home: &Arc<H>, code: &str) -> Result<GrantSummary> {
    let Some(code) = normalize_code(code) else {
        return Err(Failure::new(
            "remote_code",
            "A pairing code is eight letters and digits, like ABCD-EFGH.",
        ));
    };
    let (client, access) = signed_in(home.as_ref()).await?;
    let request = PairingRequest {
        offer: OfferKey::Code(Secret::new(code)),
        scopes: ASKED.into_iter().collect(),
    };
    let grant = client
        .pair(&access, &request)
        .await
        .map_err(|error| match error.code() {
            Some(ErrorCode::NotFound) => Failure::new(
                "remote_code",
                "No computer is showing that code. Check it, or show a new one there.",
            ),
            _ => refused_here(error),
        })?;
    let _ = refresh(home).await;
    // Waking the lister, which now has a pairing to wait on, and asks more often until answered.
    relist(home);
    Ok(grant)
}

/// Ask `host` for access once more, when nobody there answered in time.
pub async fn ask_again<H: ComputerHome>(home: &Arc<H>, host: &str) -> Result<()> {
    lock(home.computer()).asked.retain(|id| id.as_str() != host);
    refresh(home).await
}

/// Ask the server which computers are on the account, ask each not asked yet for access, and keep
/// a link to each that gave it: one is opened for each grant newly approved, and dropped for each
/// gone.
pub async fn refresh<H: ComputerHome>(home: &Arc<H>) -> Result<()> {
    let listed = list(home.as_ref()).await;
    let mut known = lock(home.computer());
    known.listed_at = Some(Instant::now());
    match listed {
        Ok(hosts) => {
            known.problem = None;
            known.hosts = hosts;
            let approved: Vec<HostId> = known
                .hosts
                .iter()
                .filter(|l| {
                    l.grant
                        .as_ref()
                        .is_some_and(|g| g.state == GrantState::Approved)
                })
                .map(|l| l.host.id.clone())
                .collect();
            known.links.retain(|host, _| approved.contains(host));
            for host in approved {
                if let std::collections::hash_map::Entry::Vacant(slot) = known.links.entry(host) {
                    let view = Arc::new(Mutex::new(HostView {
                        link: Link::Connecting,
                        shown: None,
                    }));
                    let channel = Open::new(None);
                    let task = tokio::spawn(watch(
                        Arc::clone(home),
                        slot.key().clone(),
                        Arc::clone(&view),
                        channel.clone(),
                    ));
                    slot.insert(HostLink {
                        view,
                        channel,
                        task,
                    });
                }
            }
            drop(known);
            home.changed();
            Ok(())
        }
        Err(problem) => {
            // Signed out at the server: no other computer can be reached now.
            if problem.is_signed_out() {
                known.hosts.clear();
                known.links.clear();
            }
            known.problem = Some(problem.clone());
            drop(known);
            home.changed();
            Err(problem)
        }
    }
}

/// The account's other computers and this one's access to each, once those not asked yet were.
async fn list(home: &impl ComputerHome) -> Result<Vec<Listed>> {
    let (client, access) = signed_in(home).await?;
    let mut hosts = client.hosts(&access).await.map_err(refused_here)?.hosts;
    // Signed in twice, by an earlier version, this computer is a host its other sign-in lists.
    let here = home.store().remote_host().map_err(store_failed)?;
    hosts.retain(|h| {
        !h.current
            && here
                .as_ref()
                .is_none_or(|here| here.host_id != h.id.as_str())
    });
    hosts.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.as_str().cmp(b.id.as_str())));
    let grants = client.grants(&access).await.map_err(refused_here)?.grants;
    let mut listed: Vec<Listed> = hosts
        .into_iter()
        .map(|host| Listed {
            grant: access_to(&host.id, &grants),
            host,
        })
        .collect();
    for entry in &mut listed {
        if !to_ask(entry, &lock(home.computer()).asked) {
            continue;
        }
        let request = AccessRequest {
            scopes: ASKED.into_iter().collect(),
        };
        match client.ask_access(&access, &entry.host.id, &request).await {
            Ok(grant) => {
                lock(home.computer()).asked.insert(entry.host.id.clone());
                entry.grant = Some(grant);
            }
            Err(error) if error.code() == Some(ErrorCode::Unauthenticated) => {
                return Err(refused_here(error))
            }
            // The next listing asks again: too many at once, or the server went away.
            Err(error) => {
                crate::log::note(&format!("remote: asking a computer for access: {error}"));
                break;
            }
        }
    }
    Ok(listed)
}

/// Whether to ask a computer for access now, by itself. Not one that said no, nor one that is
/// away: the request would lapse before anyone saw it. A server that does not say which device a
/// host is does not take the question either.
fn to_ask(entry: &Listed, asked: &HashSet<HostId>) -> bool {
    let unanswered = match entry.grant.as_ref().map(|g| g.state) {
        None => true,
        Some(GrantState::Expired) => !asked.contains(&entry.host.id),
        Some(_) => false,
    };
    unanswered && entry.host.device.is_some() && entry.host.online != Some(false)
}

/// Start at launch, when signed in: list the hosts, and reach those it may. Needs a Tokio runtime.
pub fn start<H: ComputerHome>(home: &Arc<H>) {
    if is_signed_in(home.as_ref()) {
        relist(home);
    }
}

/// The account's devices are not what they were: list its computers again, soon.
pub fn relist_soon(home: &impl ComputerHome) {
    home.computer().relist.notify_one();
}

fn is_signed_in(home: &impl ComputerHome) -> bool {
    matches!(home.store().remote_computer(), Ok(Some(_)))
        || matches!(home.store().remote_host(), Ok(Some(_)))
}

/// List the hosts again soon, on a task of its own: what a link learns, that its grant was taken
/// back, and what the window sees going stale, both come here.
fn relist<H: ComputerHome>(home: &Arc<H>) {
    let computer = home.computer();
    let mut lister = computer.lister.lock().unwrap_or_else(|e| e.into_inner());
    if lister.as_ref().is_none_or(|task| task.is_finished()) {
        let home = Arc::clone(home);
        *lister = Some(tokio::spawn(async move {
            loop {
                match one::settle(&home).await {
                    // Signed out is shown in the window, and is no news every minute.
                    Err(error) if !error.is_signed_out() => {
                        crate::log::note(&format!("remote: one sign-in: {}", error.message));
                    }
                    _ => {}
                }
                let _ = refresh(&home).await;
                let waiting = lock(home.computer())
                    .hosts
                    .iter()
                    .filter_map(|l| l.grant.as_ref())
                    .any(|g| g.state == GrantState::Pending);
                let every = if waiting { WAITING_RELIST } else { IDLE_RELIST };
                tokio::select! {
                    () = home.computer().relist.notified() => {}
                    () = tokio::time::sleep(every) => {}
                }
            }
        }));
    } else {
        computer.relist.notify_one();
    }
}

/// The account's other computers, as last listed, and why they could not be listed again, if so. Asks
/// again, in the background, when the list is older than [`RELIST_EVERY`].
pub fn paired<H: ComputerHome>(home: &Arc<H>) -> (Vec<Paired>, Option<Failure>) {
    let known = lock(home.computer());
    let stale = known
        .listed_at
        .is_none_or(|at| at.elapsed() >= RELIST_EVERY);
    let paired = known
        .hosts
        .iter()
        .map(|listed| Paired {
            host: listed.host.clone(),
            grant: listed.grant.clone(),
            view: known
                .links
                .get(&listed.host.id)
                .map(|link| link.view.lock().expect("host view").clone()),
        })
        .collect();
    let problem = known.problem.clone();
    drop(known);
    if stale && is_signed_in(home.as_ref()) {
        relist(home);
    }
    (paired, problem)
}

/// One host as this computer last saw it, when it may reach it.
pub fn view(home: &impl ComputerHome, host: &str) -> Option<HostView> {
    let known = lock(home.computer());
    known
        .links
        .iter()
        .find(|(id, _)| id.as_str() == host)
        .map(|(_, link)| link.view.lock().expect("host view").clone())
}

/// This computer's access to `host`: the grant in force, else what became of its last request.
fn access_to(host: &HostId, grants: &[GrantSummary]) -> Option<GrantSummary> {
    grants
        .iter()
        .filter(|g| g.host == *host)
        .max_by_key(|g| (g.state == GrantState::Approved, g.created_at))
        .cloned()
}

// --- a host's link -------------------------------------------------------------------------------

/// Keep a link to `host` for as long as this task runs.
async fn watch<H: ComputerHome>(
    home: Arc<H>,
    host: HostId,
    view: Arc<Mutex<HostView>>,
    open: Open,
) {
    let mut backoff = FIRST_BACKOFF;
    loop {
        set_link(home.as_ref(), &view, Link::Connecting);
        let began = Instant::now();
        let why = match reach(&home, &host, &view, &open).await {
            Ok(why) | Err(why) => why,
        };
        if let Some(channel) = open.send_replace(None) {
            channel.close();
        }
        set_link(
            home.as_ref(),
            &view,
            Link::Offline {
                since_ms: now_ms(),
                why,
            },
        );
        if began.elapsed() >= STEADY {
            backoff = FIRST_BACKOFF;
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

fn set_link(home: &impl ComputerHome, view: &Mutex<HostView>, link: Link) {
    let mut view = view.lock().expect("host view");
    if view.link != link {
        // A host that is away shows no rows, and one that is back shows them again.
        let listed = view
            .shown
            .as_ref()
            .is_some_and(|shown| shown.notifications.is_some());
        let comes_or_goes = (view.link == Link::Online) != (link == Link::Online);
        view.link = link;
        drop(view);
        home.changed();
        if listed && comes_or_goes {
            home.notifications_changed();
        }
    }
}

/// One connection to `host`, until it ends: why it ended, in a few words.
async fn reach<H: ComputerHome>(
    home: &Arc<H>,
    host: &HostId,
    view: &Mutex<HostView>,
    open: &Open,
) -> std::result::Result<String, String> {
    let (client, access) = signed_in(home.as_ref()).await.map_err(|f| f.message)?;
    let channel = match Channel::open(&client, &access, host, &home.client_name()).await {
        Ok(channel) => channel,
        Err(error) => {
            // Taken back meanwhile: the list says so, and drops this link.
            if matches!(
                error.code(),
                Some(ErrorCode::Forbidden | ErrorCode::NotFound | ErrorCode::Unauthenticated)
            ) {
                home.computer().relist.notify_one();
            }
            return Err(match error.code() {
                Some(ErrorCode::HostOffline) => "it is not connected".to_owned(),
                _ => error.to_string(),
            });
        }
    };
    let channel = Arc::new(channel);
    open.send_replace(Some(Arc::clone(&channel)));
    set_link(home.as_ref(), view, Link::Online);
    let follows = channel
        .host()
        .capabilities
        .iter()
        .any(|op| op == "activity.subscribe");
    let mut subscription = if follows {
        channel
            .subscribe(ActivitySubscribeParams::default())
            .await
            .ok()
    } else {
        None
    };
    // Told when its list changes, where it keeps one and says so. Without that the list is
    // read when everything else is.
    if notifications::follows(channel.host()) {
        let _ = channel.follow_notifications().await;
    }
    loop {
        match read(&channel).await {
            Ok(shown) => {
                let listed = {
                    let mut view = view.lock().expect("host view");
                    let before = view.shown.as_ref().and_then(|s| s.notifications.as_ref());
                    let listed = before != shown.notifications.as_ref();
                    view.shown = Some(shown);
                    listed
                };
                home.changed();
                if listed {
                    home.notifications_changed();
                }
            }
            Err(_) if !channel.is_open() => {}
            Err(error) => return Err(error.to_string()),
        }
        // Until its activity moves, or a while has passed.
        let moved = async {
            match subscription.as_mut() {
                Some(subscription) => match subscription.next().await {
                    Some(Followed::Events(_)) => true,
                    _ => std::future::pending().await,
                },
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            end = channel.ended() => return Ok(end.text),
            _ = moved => {}
            () = channel.notifications_changed() => {}
            () = home.computer().reread.notified() => {}
            () = tokio::time::sleep(REREAD_EVERY) => {}
        }
    }
}

/// What the host shows, read through `channel`.
async fn read(channel: &Channel) -> remote_client::channel::Result<Shown> {
    let page = channel
        .workspaces(WorkspaceListParams {
            limit: Some(MAX_PAGE),
            ..WorkspaceListParams::default()
        })
        .await?;
    let mut workspaces = Vec::new();
    let mut activity = Vec::new();
    for workspace in page.workspaces.into_iter().take(WORKSPACES_READ) {
        let sessions = channel
            .sessions(SessionListParams {
                workspace: workspace.id.clone(),
                include_ended: true,
                cursor: None,
                limit: Some(10),
            })
            .await?;
        if let Ok(recent) = channel
            .activity(ActivityListParams {
                workspace: workspace.id.clone(),
                session: None,
                cursor: None,
                limit: Some(20),
            })
            .await
        {
            activity.extend(recent.events);
        }
        workspaces.push((workspace, sessions));
    }
    activity.sort_by_key(|event| std::cmp::Reverse(event.occurred_at));
    activity.truncate(ACTIVITY_SHOWN);
    // A host that would not give it — this computer may not watch there — shows none of it.
    let notifications = if notifications::lists(channel.host()) {
        channel.notifications().await.ok()
    } else {
        None
    };
    Ok(Shown {
        host: channel.host().clone(),
        projects: page.projects,
        workspaces,
        activity,
        notifications,
        read_at_ms: now_ms(),
    })
}

// --- the session ---------------------------------------------------------------------------------

fn lock(computer: &Computer) -> std::sync::MutexGuard<'_, Known> {
    computer.known.lock().unwrap_or_else(|e| e.into_inner())
}

/// The server's client and an access credential, when signed in: with the sign-in that only
/// reaches, when there is one, else as the host this computer is.
pub(crate) async fn signed_in(home: &impl ComputerHome) -> Result<(Client, Secret)> {
    {
        // The row is read once the session is held: the sign-in may be moving.
        let mut slot = home.computer().session.lock().await;
        if let Some(row) = home.store().remote_computer().map_err(store_failed)? {
            let session = ensure(home, &mut slot, &row).await?;
            let access = access(home, session).await?;
            return Ok((Client::new(&row.server_url).map_err(failed)?, access));
        }
    }
    match home.store().remote_host().map_err(store_failed)? {
        Some(row) => account::client(home, &row).await,
        None => Err(Failure::new(
            "remote_not_signed_in",
            "This computer is not signed in.",
        )),
    }
}

/// The device this computer is at the server, when it reaches others.
pub(crate) fn device(home: &impl ComputerHome) -> Option<DeviceId> {
    let id = match home.store().remote_computer().ok()? {
        Some(row) => row.device_id,
        None => home.store().remote_host().ok()??.device_id,
    };
    DeviceId::new(id).ok()
}

/// The session, resumed from the kept refresh credential after a restart.
async fn ensure<'a>(
    home: &impl ComputerHome,
    slot: &'a mut Option<Session>,
    row: &RemoteComputerRow,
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

/// An access credential, keeping any new refresh credential under the session's device.
async fn access(home: &impl ComputerHome, session: &mut Session) -> Result<Secret> {
    let device = session.device.clone();
    session
        .access(|refresh| keep_refresh(home, device.as_str(), refresh))
        .await
        .map_err(refused_here)
}

fn keep_refresh(
    home: &impl ComputerHome,
    device: &str,
    refresh: &Secret,
) -> std::result::Result<(), String> {
    home.credentials()
        .map_err(|e| e.message)?
        .set(&refresh_entry(device), refresh)
}

fn forget_refresh(home: &impl ComputerHome, device: &str) -> std::result::Result<(), String> {
    home.credentials()
        .map_err(|e| e.message)?
        .delete(&refresh_entry(device))
}

fn store_failed(error: impl std::fmt::Display) -> Failure {
    Failure::new("remote_store", error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(host: &str, state: GrantState, created_at: i64) -> GrantSummary {
        GrantSummary {
            id: remote_proto::GrantId::new(format!("g-{host}-{created_at}")).unwrap(),
            host: HostId::new(host).unwrap(),
            host_name: host.to_uppercase(),
            device: remote_proto::DeviceId::new("d").unwrap(),
            device_name: "This computer".into(),
            device_kind: None,
            state,
            requested: ASKED.into_iter().collect(),
            scopes: Default::default(),
            projects: None,
            created_at,
            decided_at: None,
            expires_in_ms: None,
        }
    }

    /// Asked twice, once refused and once let in: the one in force counts. A no given after a
    /// request that was left waiting is the later word.
    #[test]
    fn access_is_the_grant_in_force_else_what_was_asked_last() {
        let grants = [
            grant("b", GrantState::Denied, 3),
            grant("a", GrantState::Denied, 5),
            grant("a", GrantState::Approved, 1),
            grant("b", GrantState::Pending, 2),
            grant("c", GrantState::Revoked, 1),
            grant("c", GrantState::Denied, 4),
        ];
        let to = |host: &str| {
            access_to(&HostId::new(host).unwrap(), &grants).map(|g| (g.state, g.created_at))
        };
        assert_eq!(to("a"), Some((GrantState::Approved, 1)));
        assert_eq!(to("b"), Some((GrantState::Denied, 3)));
        assert_eq!(to("c"), Some((GrantState::Denied, 4)));
        assert_eq!(to("d"), None);
    }

    #[test]
    fn a_computer_is_asked_once_and_never_after_a_no_nor_while_it_is_away() {
        let listed = |state: Option<GrantState>, online, device: bool| Listed {
            host: HostSummary {
                id: HostId::new("a").unwrap(),
                name: "A".into(),
                created_at: 1,
                last_seen_at: None,
                current: false,
                device: device.then(|| DeviceId::new("d").unwrap()),
                online,
            },
            grant: state.map(|state| grant("a", state, 1)),
        };
        let never = HashSet::new();
        let before = HashSet::from([HostId::new("a").unwrap()]);
        assert!(to_ask(&listed(None, Some(true), true), &never));
        assert!(!to_ask(&listed(None, Some(false), true), &never));
        // An earlier server: its hosts are reached with a code.
        assert!(!to_ask(&listed(None, None, false), &never));
        let lapsed = || listed(Some(GrantState::Expired), Some(true), true);
        assert!(to_ask(&lapsed(), &never));
        assert!(!to_ask(&lapsed(), &before));
        for state in [
            GrantState::Approved,
            GrantState::Pending,
            GrantState::Denied,
            GrantState::Revoked,
        ] {
            assert!(!to_ask(&listed(Some(state), Some(true), true), &never));
        }
    }
}
