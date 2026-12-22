//! A computer that lets its account's devices in by itself (docs/design/51-one-sign-in.md): the
//! real server and relay, and a host signed in as the app and `yardsort-host` are, through
//! `remote_host::account`. A device asks with no code and is let in with everything, or waits
//! for the person here when this computer asks first.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::served::*;
use remote_client::{Client, ClientError};
use remote_host::account::{self, Answer, Home, LetIn, Remote, Request};
use remote_proto::account::{Credentials, DeviceKind, Secret};
use remote_proto::pairing::{AccessRequest, GrantState, GrantSummary};
use remote_proto::{ErrorCode, HostId, ProjectGrant, Scope};
use yardsort_core::remote::host::{local_grants, CredentialStore, MemoryCredentials};
use yardsort_core::remote::serve::Context;
use yardsort_core::settings::SettingsFile;
use yardsort_core::store::Store;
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

/// A computer, and what its person was told.
struct Here {
    remote: Remote,
    store: Store,
    settings: SettingsFile,
    credentials: Arc<MemoryCredentials>,
    asked: Mutex<Vec<Request>>,
    let_in: Mutex<Vec<LetIn>>,
    _dir: tempfile::TempDir,
}

impl Home for Here {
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
    fn serve(&self, _f: &mut dyn FnMut(&Context<'_>)) {}
    fn asked(&self, request: Request) {
        self.asked.lock().unwrap().push(request);
    }
    fn let_in(&self, device: LetIn) {
        self.let_in.lock().unwrap().push(device);
    }
    fn synced(&self) {}
}

impl Here {
    fn new() -> Arc<Self> {
        let dir = tempfile::tempdir().unwrap();
        Arc::new(Self {
            remote: Remote::default(),
            store: Store::open(&dir.path().join("yardsort.db")).unwrap(),
            settings: SettingsFile::load(dir.path().join("settings.toml")),
            credentials: Arc::default(),
            asked: Mutex::default(),
            let_in: Mutex::default(),
            _dir: dir,
        })
    }

    /// Sign in as alice's Workstation, as Turn on and `sign-in` do.
    async fn sign_in(self: &Arc<Self>, s: &Served) -> HostId {
        let signed_in = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
        let client = Client::new(s.base.as_str()).unwrap();
        let server = client.describe().await.unwrap();
        let row = account::enable(self, client, &server, "Workstation", signed_in)
            .await
            .unwrap();
        HostId::new(row.host_id).unwrap()
    }

    async fn connect(self: &Arc<Self>, s: &Served, host: &HostId) {
        account::connect(self);
        until("the host is connected", || s.relay.connected(host)).await;
    }

    fn asks(&self) -> usize {
        self.asked.lock().unwrap().len()
    }

    fn told_let_in(&self) -> Vec<String> {
        let told = self.let_in.lock().unwrap();
        told.iter().map(|d| d.device_name.clone()).collect()
    }
}

const WANTS: [Scope; 5] = [
    Scope::ActivityRead,
    Scope::TerminalRead,
    Scope::TerminalControl,
    Scope::WorkflowRead,
    Scope::WorkflowDecide,
];

async fn ask(s: &Served, device: &Credentials, host: &HostId) -> Result<GrantSummary, ClientError> {
    let request = AccessRequest {
        scopes: WANTS.into_iter().collect(),
    };
    Client::new(s.base.as_str())
        .unwrap()
        .ask_access(&device.access, host, &request)
        .await
}

async fn state(s: &Served, device: &Credentials, grant: &GrantSummary) -> GrantState {
    let client = Client::new(s.base.as_str()).unwrap();
    let now = client.grant(&device.access, &grant.id).await.unwrap();
    now.state
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_sign_in_lets_the_accounts_devices_in_and_forgets_one_that_signs_out() {
    let s = Served::start(MemoryRecords::default()).await;
    let here = Here::new();
    let host = here.sign_in(&s).await;
    assert!(!account::asks_first(here.as_ref()));
    here.connect(&s, &host).await;

    let phone = s.sign_in("alice", "Ana's phone", DeviceKind::Phone).await;
    let asked = ask(&s, &phone, &host).await.unwrap();
    until("the phone is let in", || {
        here.told_let_in() == ["Ana's phone"]
    })
    .await;
    assert_eq!(state(&s, &phone, &asked).await, GrantState::Approved);
    let kept = local_grants(&here.store).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].grant.projects, ProjectGrant::All);
    for scope in WANTS {
        assert!(kept[0].grant.allows(scope), "{scope:?}");
    }
    assert_eq!(here.asks(), 0, "nobody was asked");

    // Another account's device does not even find it.
    let stranger = s.sign_in("mallory", "Phone", DeviceKind::Phone).await;
    let refused = ask(&s, &stranger, &host).await.unwrap_err();
    assert_eq!(refused.code(), Some(ErrorCode::NotFound));

    // Signed out, it is off this computer's list with nobody here doing anything.
    let client = Client::new(s.base.as_str()).unwrap();
    client
        .revoke_device(&phone.access, &phone.device)
        .await
        .unwrap();
    until("the phone is forgotten here", || {
        local_grants(&here.store).unwrap().is_empty()
    })
    .await;
    account::disconnect(here.as_ref()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_taken_off_here_is_not_let_back_in_by_asking_again() {
    let s = Served::start(MemoryRecords::default()).await;
    let here = Here::new();
    let host = here.sign_in(&s).await;
    here.connect(&s, &host).await;
    let phone = s.sign_in("alice", "Old phone", DeviceKind::Phone).await;
    let asked = ask(&s, &phone, &host).await.unwrap();
    until("the phone is let in", || here.told_let_in().len() == 1).await;

    account::revoke(here.as_ref(), asked.id.to_string())
        .await
        .unwrap();
    let refused = ask(&s, &phone, &host).await.unwrap_err();
    assert_eq!(refused.code(), Some(ErrorCode::Forbidden));
    assert!(local_grants(&here.store).unwrap().is_empty());
    account::disconnect(here.as_ref()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn asking_first_a_device_waits_for_the_answer_and_is_let_in_once_asking_is_turned_off() {
    let s = Served::start(MemoryRecords::default()).await;
    let here = Here::new();
    // Chosen before signing in: kept through it, so no device gets in first.
    account::set_ask_first(here.as_ref(), true).await.unwrap();
    let host = here.sign_in(&s).await;
    assert!(account::asks_first(here.as_ref()));
    here.connect(&s, &host).await;

    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    let first = ask(&s, &phone, &host).await.unwrap();
    until("the person here is asked", || here.asks() == 1).await;
    assert_eq!(state(&s, &phone, &first).await, GrantState::Pending);
    assert!(local_grants(&here.store).unwrap().is_empty());
    // Their answer, and no more than it, is what the device gets.
    let answer = Answer::Allow {
        control: false,
        workflows: false,
        projects: None,
    };
    account::answer(here.as_ref(), first.id.to_string(), answer)
        .await
        .unwrap();
    let kept = local_grants(&here.store).unwrap();
    assert!(!kept[0].grant.allows(Scope::TerminalControl));

    let tablet = s.sign_in("alice", "Tablet", DeviceKind::Phone).await;
    let second = ask(&s, &tablet, &host).await.unwrap();
    until("the person here is asked again", || here.asks() == 2).await;
    assert!(here.told_let_in().is_empty());
    account::set_ask_first(here.as_ref(), false).await.unwrap();
    assert_eq!(state(&s, &tablet, &second).await, GrantState::Approved);
    assert_eq!(here.told_let_in(), ["Tablet"]);
    // The phone keeps what it was given: turning asking off widens nothing.
    let kept = local_grants(&here.store).unwrap();
    let phone = kept.iter().find(|g| g.device_name == "Phone").unwrap();
    assert!(!phone.grant.allows(Scope::TerminalControl));
    account::disconnect(here.as_ref()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_signed_in_from_before_goes_on_asking_when_it_signs_in_again() {
    let s = Served::start(MemoryRecords::default()).await;
    let here = Here::new();
    let host = here.sign_in(&s).await;
    // As an earlier version left it: signed in, with nothing said about asking.
    here.settings
        .update(|settings| settings.remote.ask_first = None)
        .unwrap();
    assert_eq!(here.sign_in(&s).await, host, "the same host");
    assert!(account::asks_first(here.as_ref()));
    here.connect(&s, &host).await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    ask(&s, &phone, &host).await.unwrap();
    until("the person here is asked", || here.asks() == 1).await;
    assert!(here.told_let_in().is_empty());
    account::disconnect(here.as_ref()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_asked_while_this_computer_was_offline_is_let_in_when_it_is_back() {
    let s = Served::start(MemoryRecords::default()).await;
    let here = Here::new();
    let host = here.sign_in(&s).await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    let asked = ask(&s, &phone, &host).await.unwrap();
    assert_eq!(asked.state, GrantState::Pending);
    here.connect(&s, &host).await;
    until("the phone is let in", || here.told_let_in() == ["Phone"]).await;
    assert_eq!(state(&s, &phone, &asked).await, GrantState::Approved);
    account::disconnect(here.as_ref()).await;
}
