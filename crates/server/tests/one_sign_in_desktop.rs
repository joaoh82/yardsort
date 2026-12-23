//! One sign-in per desktop (docs/design/51-one-sign-in.md §9): the real server and relay, and
//! computers signed in as the app is. Each is reached and reaches with the one sign-in, an earlier
//! version's two become one, and a device can be taken off the account.

mod common;

use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::served::*;
use remote_client::Client;
use remote_host::account::{self, Home, LetIn, Remote, Request};
use remote_host::computer::one::{self, Keep, Two};
use remote_host::computer::{self, Computer, ComputerHome, Link};
use remote_proto::account::{Credentials, DeviceKind, DeviceSummary, Secret};
use remote_proto::pairing::{AccessRequest, GrantState};
use remote_proto::{HostId, Scope, PROTOCOL_MINOR};
use yardsort_core::remote::host::{local_grants, CredentialStore, MemoryCredentials};
use yardsort_core::remote::serve::Context;
use yardsort_core::remote::HostIdentity;
use yardsort_core::settings::SettingsFile;
use yardsort_core::store::{RemoteOpened, Store};
use yardsort_server::records::MemoryRecords;

const SOON: Duration = Duration::from_secs(20);

async fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < SOON, "timed out waiting until {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

struct Kept(Arc<MemoryCredentials>);

impl CredentialStore for Kept {
    fn get(&self, name: &str) -> Result<Option<Secret>, String> {
        self.0.get(name)
    }
    fn set(&self, name: &str, secret: &Secret) -> Result<(), String> {
        self.0.set(name, secret)
    }
    fn delete(&self, name: &str) -> Result<(), String> {
        self.0.delete(name)
    }
}

/// A computer running the app: its records and credentials outlive one run of it.
struct Desk {
    remote: Remote,
    computer: Computer,
    store: Store,
    settings: SettingsFile,
    credentials: Arc<MemoryCredentials>,
    git: yardsort_core::git::Git,
    terminals: pty_host::PtyHost,
    let_in: Mutex<Vec<LetIn>>,
    asked: Mutex<Vec<Request>>,
    dir: Arc<tempfile::TempDir>,
}

impl Home for Desk {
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
        Ok(Box::new(Kept(self.credentials.clone())))
    }
    fn serve(&self, f: &mut dyn FnMut(&Context<'_>)) {
        let Some(row) = self.store.remote_host().unwrap() else {
            return;
        };
        f(&Context {
            store: &self.store,
            git: &self.git,
            terminals: &self.terminals,
            host: &HostIdentity {
                id: HostId::new(row.host_id).unwrap(),
                name: row.name,
            },
            interactive: true,
            starting: None,
            workflow: None,
            conversations: None,
            tests: None,
            pulls: None,
            notifications: None,
        });
    }
    fn asked(&self, request: Request) {
        self.asked.lock().unwrap().push(request);
    }
    fn let_in(&self, device: LetIn) {
        self.let_in.lock().unwrap().push(device);
    }
    fn devices_changed(&self) {
        computer::relist_soon(self);
    }
}

impl ComputerHome for Desk {
    fn computer(&self) -> &Computer {
        &self.computer
    }
    fn client_name(&self) -> String {
        "desk-test/1".into()
    }
    fn changed(&self) {}
}

impl Desk {
    fn new() -> Arc<Self> {
        Self::open(Arc::new(tempfile::tempdir().unwrap()), Arc::default())
    }

    fn open(dir: Arc<tempfile::TempDir>, credentials: Arc<MemoryCredentials>) -> Arc<Self> {
        Arc::new(Self {
            remote: Remote::default(),
            computer: Computer::default(),
            store: Store::open(&dir.path().join("yardsort.db")).unwrap(),
            settings: SettingsFile::load(dir.path().join("settings.toml")),
            credentials,
            git: yardsort_core::git::testing::git(),
            terminals: pty_host::PtyHost::new(Arc::new(|_| {})),
            let_in: Mutex::default(),
            asked: Mutex::default(),
            dir,
        })
    }

    /// The app closed and opened again: the same records and credentials, nothing in memory.
    async fn restarted(self: Arc<Self>) -> Arc<Self> {
        account::disconnect(self.as_ref()).await;
        computer::stop(self.as_ref());
        Self::open(self.dir.clone(), self.credentials.clone())
    }

    /// Sign in to be reached, at `at`, and nothing more.
    async fn as_host(self: &Arc<Self>, s: &Served, at: &str, who: &str, name: &str) -> Credentials {
        let signed_in = s.sign_in(who, name, DeviceKind::Host).await;
        let client = Client::new(at).unwrap();
        let server = client.describe().await.unwrap();
        account::enable(self, client, &server, name, signed_in.clone())
            .await
            .unwrap();
        signed_in
    }

    /// Sign in only to reach others, and stop there, as an earlier version's second sign-in.
    async fn as_computer(self: &Arc<Self>, s: &Served, at: &str, who: &str) -> Credentials {
        let signed_in = s.sign_in(who, "Desk", DeviceKind::Computer).await;
        let client = Client::new(at).unwrap();
        let server = client.describe().await.unwrap();
        computer::sign_in(self, client, &server, "Desk", signed_in.clone())
            .await
            .unwrap();
        signed_in
    }

    fn start(self: &Arc<Self>) {
        account::connect(self);
        computer::start(self);
    }

    fn reaches(self: &Arc<Self>, name: &str) -> bool {
        computer::paired(self).0.iter().any(|p| {
            p.host.name == name
                && p.view
                    .as_ref()
                    .is_some_and(|v| v.link == Link::Online && v.shown.is_some())
        })
    }

    fn access(self: &Arc<Self>, name: &str) -> Option<GrantState> {
        let (paired, _) = computer::paired(self);
        let paired = paired.into_iter().find(|p| p.host.name == name)?;
        Some(paired.grant?.state)
    }
}

async fn devices(s: &Served, access: &Secret) -> Vec<DeviceSummary> {
    let client = Client::new(s.base.as_str()).unwrap();
    let mut devices = client.devices(access).await.unwrap().devices;
    devices.retain(|d| d.revoked_at.is_none());
    devices
}

#[tokio::test(flavor = "multi_thread")]
async fn two_computers_signed_in_once_each_reach_each_other_with_nobody_answering() {
    let s = Served::start(MemoryRecords::default()).await;
    let at = s.base.as_str();
    let (desk, box_) = (Desk::new(), Desk::new());
    desk.as_host(&s, at, "alice", "Desk").await;
    desk.start();
    box_.as_host(&s, at, "alice", "Box").await;
    box_.start();
    // The first is told of the second, and does not wait for its next look.
    until("each reaches the other", || {
        desk.reaches("Box") && box_.reaches("Desk")
    })
    .await;
    assert!(desk.asked.lock().unwrap().is_empty());
    assert_eq!(desk.let_in.lock().unwrap()[0].device_name, "Box");

    // One device each at the server, which knows where they are.
    let listed = one::devices(desk.as_ref()).await.unwrap();
    let shown: Vec<_> = listed
        .iter()
        .map(|d| (d.name.as_str(), d.computer, d.current, d.online))
        .collect();
    assert_eq!(
        shown,
        [
            ("Desk", true, true, Some(true)),
            ("Box", true, false, Some(true))
        ]
    );
    account::disconnect(box_.as_ref()).await;
    let start = Instant::now();
    while one::devices(desk.as_ref()).await.unwrap()[1].online != Some(false) {
        assert!(start.elapsed() < SOON, "the box never went offline");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_asks_first_is_asked_once_and_a_no_is_kept() {
    let s = Served::start(MemoryRecords::default()).await;
    let at = s.base.as_str();
    let (desk, box_) = (Desk::new(), Desk::new());
    account::set_ask_first(box_.as_ref(), true).await.unwrap();
    box_.as_host(&s, at, "alice", "Box").await;
    account::connect(&box_);
    until("the box is connected", || {
        s.relay
            .connected(&HostId::new(box_.store.remote_host().unwrap().unwrap().host_id).unwrap())
    })
    .await;
    desk.as_host(&s, at, "alice", "Desk").await;
    desk.start();
    until("the box's person is asked", || {
        !box_.asked.lock().unwrap().is_empty()
    })
    .await;
    assert_eq!(desk.access("Box"), Some(GrantState::Pending));
    let asked = box_.asked.lock().unwrap()[0].grant_id.clone();
    account::answer(box_.as_ref(), asked, account::Answer::Deny)
        .await
        .unwrap();
    until("the desk knows", || {
        desk.access("Box") == Some(GrantState::Denied)
    })
    .await;
    let box_id = box_.store.remote_host().unwrap().unwrap().host_id;
    computer::ask_again(&desk, &box_id).await.unwrap();
    assert_eq!(desk.access("Box"), Some(GrantState::Denied));
    assert_eq!(box_.asked.lock().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_sign_ins_in_one_account_become_the_hosts_and_the_desk_lets_devices_in() {
    let s = Served::start(MemoryRecords::default()).await;
    let at = s.base.as_str();
    let desk = Desk::new();
    let host = desk.as_host(&s, at, "alice", "Desk").await;
    let reaching = desk.as_computer(&s, at, "alice").await;
    // As an earlier version left it: signed in before there was a choice, and asking.
    desk.settings
        .update(|settings| settings.remote.ask_first = None)
        .unwrap();
    desk.store
        .set_remote_opened(RemoteOpened::SignedInBefore)
        .unwrap();
    let desk = desk.restarted().await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    let id = HostId::new(desk.store.remote_host().unwrap().unwrap().host_id).unwrap();
    let request = AccessRequest {
        scopes: [Scope::WorkspaceRead, Scope::TerminalControl].into(),
    };
    Client::new(at)
        .unwrap()
        .ask_access(&phone.access, &id, &request)
        .await
        .unwrap();

    desk.start();
    until("one sign-in is left", || {
        desk.store.remote_computer().unwrap().is_none()
    })
    .await;
    until("the phone that waited is let in", || {
        local_grants(&desk.store).unwrap().len() == 1
    })
    .await;
    assert!(!account::asks_first(desk.as_ref()));
    assert_eq!(desk.store.remote_opened().unwrap(), RemoteOpened::ToTell);
    assert_eq!(one::two(desk.as_ref()), None);
    let entry = computer::refresh_entry(reaching.device.as_str());
    assert!(desk.credentials.get(&entry).unwrap().is_none());
    let left = devices(&s, &phone.access).await;
    assert!(left.iter().any(|d| d.id == host.device));
    assert!(!left.iter().any(|d| d.id == reaching.device));

    // Told once, and the sign-in that stayed reaches others.
    desk.store.set_remote_opened(RemoteOpened::Settled).unwrap();
    let box_ = Desk::new();
    box_.as_host(&s, at, "alice", "Box").await;
    box_.start();
    until("the desk reaches the box", || desk.reaches("Box")).await;
    assert_eq!(desk.store.remote_opened().unwrap(), RemoteOpened::Settled);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_desk_whose_settings_cannot_be_read_goes_on_asking() {
    let s = Served::start(MemoryRecords::default()).await;
    let desk = Desk::new();
    desk.as_host(&s, s.base.as_str(), "alice", "Desk").await;
    desk.store
        .set_remote_opened(RemoteOpened::SignedInBefore)
        .unwrap();
    std::fs::write(desk.dir.path().join("settings.toml"), "[remote\nask").unwrap();
    let desk = desk.restarted().await;
    assert!(desk.settings.problem().is_some());
    desk.start();
    until("it was listed", || {
        s.relay
            .connected(&HostId::new(desk.store.remote_host().unwrap().unwrap().host_id).unwrap())
    })
    .await;
    computer::refresh(&desk).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(account::asks_first(desk.as_ref()));
    assert_eq!(
        desk.store.remote_opened().unwrap(),
        RemoteOpened::SignedInBefore
    );
    assert!(desk.dir.path().join("settings.toml").exists());
}

/// A desk signed in twice, to be reached as alice and to reach as bob.
async fn in_two_accounts(s: &Served) -> (Arc<Desk>, Credentials, Credentials) {
    let at = s.base.as_str();
    let desk = Desk::new();
    let alice = desk.as_host(s, at, "alice", "Desk").await;
    let bob = desk.as_computer(s, at, "bob").await;
    desk.store
        .set_remote_opened(RemoteOpened::SignedInBefore)
        .unwrap();
    desk.settings
        .update(|settings| settings.remote.ask_first = None)
        .unwrap();
    let desk = desk.restarted().await;
    desk.start();
    until("both accounts are seen", || {
        one::two(desk.as_ref()) == Some(Two::Accounts)
    })
    .await;
    // Nothing has changed, and nothing does until the person says.
    assert!(desk.store.remote_host().unwrap().is_some());
    assert!(desk.store.remote_computer().unwrap().is_some());
    assert!(account::asks_first(desk.as_ref()));
    (desk, alice, bob)
}

#[tokio::test(flavor = "multi_thread")]
async fn of_two_accounts_the_one_it_is_reached_in_can_stay() {
    let s = Served::start(MemoryRecords::default()).await;
    let (desk, _alice, _bob) = in_two_accounts(&s).await;
    let phone = s.sign_in("bob", "Phone", DeviceKind::Phone).await;
    one::keep(&desk, Keep::Host).await.unwrap();
    assert!(desk.store.remote_computer().unwrap().is_none());
    assert!(desk.store.remote_host().unwrap().is_some());
    assert_eq!(devices(&s, &phone.access).await.len(), 1, "bob's phone");
    let box_ = Desk::new();
    box_.as_host(&s, s.base.as_str(), "alice", "Box").await;
    box_.start();
    until("it reaches alice's computers", || desk.reaches("Box")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn of_two_accounts_the_one_it_reaches_in_can_stay_and_it_is_reached_there() {
    let s = Served::start(MemoryRecords::default()).await;
    let (desk, _alice, bob) = in_two_accounts(&s).await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    one::keep(&desk, Keep::Computer).await.unwrap();
    assert!(desk.store.remote_computer().unwrap().is_none());
    let row = desk.store.remote_host().unwrap().unwrap();
    assert_eq!(row.device_id, bob.device.to_string(), "no new sign-in");
    assert_eq!(devices(&s, &phone.access).await.len(), 1, "alice's phone");
    let hosts = Client::new(s.base.as_str())
        .unwrap()
        .hosts(&phone.access)
        .await
        .unwrap();
    assert!(hosts.hosts.is_empty(), "{hosts:?}");
    let box_ = Desk::new();
    box_.as_host(&s, s.base.as_str(), "bob", "Box").await;
    box_.start();
    until("bob's computers reach each other", || {
        desk.reaches("Box") && box_.reaches("Desk")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_desk_stops_being_used_by_others_and_starts_again_on_one_sign_in() {
    let s = Served::start(MemoryRecords::default()).await;
    let at = s.base.as_str();
    let (desk, box_) = (Desk::new(), Desk::new());
    let signed_in = desk.as_host(&s, at, "alice", "Desk").await;
    desk.start();
    box_.as_host(&s, at, "alice", "Box").await;
    box_.start();
    until("each reaches the other", || {
        desk.reaches("Box") && box_.reaches("Desk")
    })
    .await;

    one::unshare(&desk).await.unwrap();
    assert!(desk.store.remote_host().unwrap().is_none());
    assert!(local_grants(&desk.store).unwrap().is_empty());
    assert!(account::link(desk.as_ref()).is_none());
    computer::refresh(&box_).await.unwrap();
    assert!(computer::paired(&box_).0.is_empty(), "the box lists it");
    until("the desk still reaches the box", || desk.reaches("Box")).await;
    // Still on the account, as a computer nobody can use.
    let listed = one::devices(box_.as_ref()).await.unwrap();
    let there = listed.iter().find(|d| d.name == "Desk").unwrap();
    assert_eq!((there.computer, &there.host), (true, &None));

    // The one sign-in outlives a restart on either side of the move.
    let desk = desk.restarted().await;
    desk.start();
    until("it reaches the box after a restart", || desk.reaches("Box")).await;
    let row = one::share(&desk).await.unwrap();
    assert_eq!(row.device_id, signed_in.device.to_string());
    let desk = desk.restarted().await;
    desk.start();
    computer::refresh(&box_).await.unwrap();
    until("each reaches the other again", || {
        desk.reaches("Box") && box_.reaches("Desk")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_taken_off_the_account_reaches_nothing_and_is_reached_by_nothing() {
    let s = Served::start(MemoryRecords::default()).await;
    let at = s.base.as_str();
    let (desk, box_) = (Desk::new(), Desk::new());
    desk.as_host(&s, at, "alice", "Desk").await;
    desk.start();
    let there = box_.as_host(&s, at, "alice", "Box").await;
    box_.start();
    until("each reaches the other", || {
        desk.reaches("Box") && box_.reaches("Desk")
    })
    .await;
    let own = desk.store.remote_host().unwrap().unwrap().device_id;
    assert!(one::remove(&desk, &own).await.is_err(), "itself");

    one::remove(&desk, there.device.as_str()).await.unwrap();
    assert!(computer::paired(&desk).0.is_empty());
    assert!(local_grants(&desk.store).unwrap().is_empty());
    assert_eq!(one::devices(desk.as_ref()).await.unwrap().len(), 1);
    until("the box is signed out", || !box_.reaches("Desk")).await;
    let refused = one::devices(box_.as_ref()).await.unwrap_err();
    assert!(refused.is_signed_out(), "{refused:?}");

    // Signing out here goes at the server too.
    one::sign_out(desk.as_ref()).await.unwrap();
    assert!(desk.store.remote_host().unwrap().is_none());
    assert!(desk.store.remote_computer().unwrap().is_none());
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    assert_eq!(devices(&s, &phone.access).await.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_desk_nobody_else_uses_still_exports_and_deletes_its_account() {
    let s = Served::start_allowing(
        MemoryRecords::default(),
        yardsort_server::http::Options::default(),
        yardsort_server::relay::Relay::default(),
        vec![common::idp::APP.into(), "http://127.0.0.1/signed-in".into()],
    )
    .await;
    let desk = Desk::new();
    desk.as_host(&s, s.base.as_str(), "alice", "Desk").await;
    desk.start();
    one::unshare(&desk).await.unwrap();
    let export = one::export(desk.as_ref()).await.unwrap();
    assert_eq!(
        (export.account.devices.len(), export.account.hosts.len()),
        (1, 0)
    );

    let (_, sign_in) = one::begin_delete(desk.as_ref()).await.unwrap();
    let to_provider = location(&s.client.get(sign_in.url().clone()).send().await.unwrap());
    let (code, state) = s.idp.approve(&to_provider, "alice");
    let mut callback = s.base.join("v1/login/callback").unwrap();
    callback
        .query_pairs_mut()
        .append_pair("code", &code)
        .append_pair("state", &state);
    let back = location(&s.client.get(callback).send().await.unwrap());
    let code = back.query_pairs().find(|(k, _)| k == "code").unwrap().1;
    let deleted = one::finish_delete(desk.as_ref(), sign_in, code.into_owned())
        .await
        .unwrap();
    assert_eq!(deleted.devices, 1);
    assert!(desk.store.remote_computer().unwrap().is_none());
    assert!(desk.store.remote_host().unwrap().is_none());
}

/// The server as `s` serves it, but saying that it speaks the minor in the cell.
async fn saying_its_minor_is(s: &Served, minor: Arc<AtomicU16>) -> String {
    use axum::body::{to_bytes, Body};
    use axum::extract::Request as Asked;
    use axum::response::Response;
    let base = s.base.clone();
    let client = s.client.clone();
    let app = axum::Router::new().fallback(move |asked: Asked| {
        let (base, client, minor) = (base.clone(), client.clone(), minor.clone());
        async move {
            let (parts, body) = asked.into_parts();
            let path = parts.uri.path_and_query().unwrap().as_str().to_owned();
            let mut headers = parts.headers;
            headers.remove("host");
            let answer = client
                .request(parts.method, base.join(&path).unwrap())
                .headers(headers)
                .body(to_bytes(body, usize::MAX).await.unwrap())
                .send()
                .await
                .unwrap();
            let status = answer.status();
            let mut body = answer.bytes().await.unwrap().to_vec();
            if path == "/v1/server" {
                let mut says: serde_json::Value = serde_json::from_slice(&body).unwrap();
                says["protocol"]["minor"] = minor.load(Ordering::SeqCst).into();
                body = serde_json::to_vec(&says).unwrap();
            }
            Response::builder()
                .status(status)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    at
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_server_leaves_both_sign_ins_until_it_is_updated() {
    let s = Served::start(MemoryRecords::default()).await;
    let minor = Arc::new(AtomicU16::new(16));
    let at = saying_its_minor_is(&s, minor.clone()).await;
    let desk = Desk::new();
    desk.as_host(&s, &at, "alice", "Desk").await;
    desk.as_computer(&s, &at, "alice").await;
    desk.store
        .set_remote_opened(RemoteOpened::SignedInBefore)
        .unwrap();
    desk.settings
        .update(|settings| settings.remote.ask_first = None)
        .unwrap();
    computer::start(&desk);
    until("the server is seen to be old", || {
        one::two(desk.as_ref()) == Some(Two::OldServer)
    })
    .await;
    assert!(desk.store.remote_computer().unwrap().is_some());
    assert!(account::asks_first(desk.as_ref()));

    minor.store(PROTOCOL_MINOR, Ordering::SeqCst);
    computer::relist_soon(desk.as_ref());
    until("one sign-in is left", || {
        desk.store.remote_computer().unwrap().is_none()
            && desk.store.remote_opened().unwrap() == RemoteOpened::ToTell
    })
    .await;
}
