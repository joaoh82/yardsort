//! The keeper and a window taking turns with one profile and one sign-in, on every system: real
//! processes, a real terminal daemon, and a stand-in server that takes each refresh credential
//! once, counts the links it is given, and asks each one as a device would.
//!
//! It has a `main` of its own, because the window, the keeper and the daemon are all this same
//! executable run again with a flag. The window is the app's without its webview: the same claim on
//! the profile, the same link, the same drivers, and the same way of starting a keeper.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use remote_host::account;
use remote_host::keeper;
use remote_host::windowless::{Credentials as Reached, Notify, Place, Windowless};
use remote_proto::account::{Credentials, Secret, TokenRequest};
use remote_proto::relay::{ChannelOpen, Greeting, LinkFrame};
use remote_proto::{DeviceId, GrantId, HostId, ProjectGrant, Scope};
use remote_proto::{ErrorCode, RemoteError};
use serde_json::json;
use yardsort_core::forge::PullRequest;
use yardsort_core::one_copy::{self, Claim};
use yardsort_core::presence::{carried_out, holder, Holder};
use yardsort_core::remote::host::{keep_approved, refresh_entry, CredentialStore, FileCredentials};
use yardsort_core::schedule::{Draft, IfMissed, ScheduleNotify, ScheduleSpec, ScheduleTarget};
use yardsort_core::store::{RemoteHostRow, Store, WorkspaceRow};
use yardsort_core::workflow::{runs, waits};

const HOST: &str = "7f3c1a2b-0d4e-4f5a-8b6c-1d2e3f4a5b6c";
const DEVICE: &str = "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d";
const WINDOW: &str = "--window";
const SOON: Duration = Duration::from_secs(20);
/// The longest a device may be without this computer as the profile changes hands.
const GAP: Duration = Duration::from_secs(5);

fn main() {
    yardsort_core::env::print_env_and_exit_if_asked();
    yardsort_core::daemon::run_daemon_and_exit_if_asked();
    yardsort_core::activity::hook::run_hook_and_exit_if_asked();
    // Beside the data directory: the keeper's first argument, but for one started at login.
    let kept = || {
        let given = std::env::args_os().nth(2).map(PathBuf::from);
        given.or_else(yardsort_core::paths::data_dir).unwrap()
    };
    keeper::run_and_exit_if_asked(
        || reached(&kept()),
        || noting(&kept(), "keeper"),
        || std::fs::write(kept().join("stayed"), "").unwrap(),
    );
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|flag| flag == WINDOW) {
        window(Path::new(&args.next().unwrap()));
    }

    // Short, for the sockets in it: a socket's path has little room.
    let mut folder = tempfile::Builder::new();
    folder.prefix("ysk");
    let dir = if cfg!(unix) {
        folder.tempdir_in("/tmp").or_else(|_| folder.tempdir())
    } else {
        folder.tempdir()
    }
    .unwrap();
    alone_in(dir.path());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _inside = runtime.enter();

    macro_rules! run {
        ($($test:ident),+ $(,)?) => {$(
            let started = Instant::now();
            $test(&Computer::new(&dir.path().join(stringify!($test).split('_').next().unwrap()), &runtime));
            println!("test {} ... ok ({:.1?})", stringify!($test), started.elapsed());
        )+};
    }
    run![
        closing_crashing_and_opening_hand_the_computer_over,
        superseded_keepers_give_way_to_the_last_windows,
        newer_databases_are_left_alone,
        unshared_computers_are_not_kept,
        off_with_the_window_when_that_was_chosen,
        logins_bring_the_computer_back_with_no_window,
        terminals_stopped_with_the_window_do_not_take_the_computer_offline,
        refreshes_under_way_are_finished_before_the_window_has_the_sign_in,
        signed_out_at_the_server_the_keeper_goes,
        work_goes_on_whoever_has_the_profile,
        runs_under_way_keep_it_with_no_device_let_in,
        turned_off_work_waits_for_a_window,
        held_up_passes_end_with_their_keeper,
        times_that_come_as_the_profile_changes_hands_fire_once,
    ];
}

/// Nothing of the computer or the session this test runs in. Before any thread is started.
fn alone_in(dir: &Path) {
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("YARDSORT_") {
            std::env::remove_var(name);
        }
    }
    #[cfg(unix)]
    {
        for name in ["home", "run"] {
            std::fs::create_dir(dir.join(name)).unwrap();
        }
        std::env::set_var("HOME", dir.join("home"));
        std::env::set_var("XDG_RUNTIME_DIR", dir.join("run"));
        std::env::set_var("SHELL", "/bin/sh");
    }
    let _ = dir;
}

fn reached(data_dir: &Path) -> Reached {
    let kept = data_dir.join("credentials");
    Box::new(move || Ok(Box::new(FileCredentials::new(&kept).unwrap()) as Box<dyn CredentialStore>))
}

/// Shows a notification by adding a line to a file: who shows it, and what it says. While there is
/// a `held` file beside it, it does not come back, and nor does the pass that shows it.
fn noting(data_dir: &Path, who: &'static str) -> Notify {
    let (shown, held) = (data_dir.join("shown"), data_dir.join("held"));
    Arc::new(move |title, body| {
        while who == "keeper" && held.exists() {
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&shown)
            .unwrap();
        let body = body.unwrap_or_default().replace('\n', " ");
        // One write, so that a reader never sees half a line.
        file.write_all(format!("{who}: {title} | {body}\n").as_bytes())
            .map_err(|e| e.to_string())
    })
}

/// What the app does, but for its webview: have the profile or give way, serve, and leave a keeper
/// waiting. It closes when told to, all at once, as the app's process does.
fn window(data_dir: &Path) -> ! {
    let hold = match one_copy::claim(data_dir, one_copy::PATIENCE) {
        Claim::Ours(hold) => hold,
        Claim::Shown => {
            println!("shown");
            std::process::exit(0);
        }
        other => panic!("{other:?}"),
    };
    let _hold = hold.watch(|| true);
    let settings = data_dir.join("settings.toml");
    let place = Place {
        data_dir: data_dir.to_owned(),
        settings: settings.clone(),
        credentials: reached(data_dir),
    };
    let host = Windowless::start(place, &|said| panic!("nothing should go wrong: {said}")).unwrap();
    let driving = host.drive(noting(data_dir, "window"));
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async { account::connect(&host) });
    let mut keepers = vec![keeper::spawn(data_dir, &settings).unwrap()];
    println!("ours");
    for line in std::io::stdin().lines() {
        match line.unwrap().as_str() {
            // As a window that got the profile ahead of the keeper before it leaves things.
            "another keeper" => keepers.push(keeper::spawn(data_dir, &settings).unwrap()),
            _ => break,
        }
    }
    driving.stop_within(Duration::from_secs(5));
    std::process::exit(0)
}

/// What the stand-in server knows.
#[derive(Default)]
struct Server {
    /// The one refresh credential that works.
    refresh: String,
    issued: usize,
    /// Refresh credentials that did not work: for this server, a stolen sign-in.
    refused: Vec<String>,
    signed_out: bool,
    /// How long a refresh takes to answer, once it has been taken.
    slow: Duration,
    refreshing: usize,
    links: Vec<Link>,
}

struct Link {
    opened: Instant,
    /// When a device's channel was answered on it.
    answered: Option<Instant>,
    closed: Option<Instant>,
}

type Shared = Arc<Mutex<Server>>;

fn told(server: &Shared) -> MutexGuard<'_, Server> {
    server
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

async fn token(State(server): State<Shared>, Json(asked): Json<TokenRequest>) -> Response {
    let TokenRequest::Refresh { refresh } = asked else {
        panic!("nothing signs in here");
    };
    let (answer, slow) = {
        let mut server = told(&server);
        if server.signed_out || refresh.expose() != server.refresh {
            if !server.signed_out {
                server.refused.push(refresh.expose().to_owned());
            }
            let error = RemoteError::new(ErrorCode::Unauthenticated, "Sign in again.");
            return (StatusCode::UNAUTHORIZED, Json(error)).into_response();
        }
        server.issued += 1;
        server.refreshing += 1;
        server.refresh = format!("refresh-{}", server.issued);
        let answer = Credentials {
            device: DeviceId::new(DEVICE).unwrap(),
            access: Secret::new("access"),
            access_expires_in_ms: 3_600_000,
            refresh: Secret::new(server.refresh.clone()),
            email: None,
        };
        (answer, server.slow)
    };
    tokio::time::sleep(slow).await;
    told(&server).refreshing -= 1;
    Json(answer).into_response()
}

async fn upgrade(State(server): State<Shared>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| link(server, socket))
}

/// One link: a device comes through it at once, and it is kept until the computer goes.
async fn link(server: Shared, mut socket: WebSocket) {
    let Some(Ok(Message::Text(_ticket))) = socket.next().await else {
        return;
    };
    let greeting = serde_json::to_string(&Greeting::Connected {
        host: HostId::new(HOST).unwrap(),
    })
    .unwrap();
    socket.send(Message::Text(greeting.into())).await.unwrap();
    let at = {
        let mut server = told(&server);
        server.links.push(Link {
            opened: Instant::now(),
            answered: None,
            closed: None,
        });
        server.links.len() - 1
    };
    let device = ChannelOpen {
        device: DeviceId::new("device-phone").unwrap(),
        grant: GrantId::new("g-phone").unwrap(),
        kind: remote_proto::account::DeviceKind::Phone,
    };
    let hello = json!({"client": "test-phone/1", "protocols": [1]}).to_string();
    for frame in [
        LinkFrame::Open(1, device),
        LinkFrame::Text(1, hello.as_bytes()),
    ] {
        let _ = socket.send(Message::Binary(frame.encode().into())).await;
    }
    while let Some(Ok(message)) = socket.next().await {
        let Message::Binary(bytes) = message else {
            continue;
        };
        if let Ok(LinkFrame::Text(1, text)) = LinkFrame::decode(&bytes) {
            assert!(String::from_utf8_lossy(text).contains("welcome"));
            told(&server).links[at]
                .answered
                .get_or_insert(Instant::now());
        }
    }
    told(&server).links[at].closed = Some(Instant::now());
}

/// A computer signed in at a server of its own, with a phone let in.
struct Computer {
    data: PathBuf,
    server: Shared,
}

impl Computer {
    fn new(dir: &Path, runtime: &tokio::runtime::Runtime) -> Self {
        let server = Shared::default();
        told(&server).refresh = "refresh-0".into();
        let app = Router::new()
            .route("/v1/token", post(token))
            .route(
                "/v1/relay/tickets",
                post(|| async { Json(json!({"ticket": "ys1.rl.fake", "expiresInMs": 60000})) }),
            )
            .route("/v1/relay", get(upgrade))
            .fallback(|| async {
                let error = RemoteError::new(ErrorCode::NotFound, "Not in this test.");
                (StatusCode::NOT_FOUND, Json(error))
            })
            .with_state(server.clone());
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        runtime.spawn(async move { axum::serve(listener, app).await.unwrap() });

        let data = dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let store = Store::open(&data.join("yardsort.db")).unwrap();
        store
            .set_remote_host(&RemoteHostRow {
                server_url: base,
                server_id: "srv".into(),
                host_id: HOST.into(),
                device_id: DEVICE.into(),
                name: "Workstation".into(),
                enabled_at: 1,
                email: None,
            })
            .unwrap();
        keep_approved(
            &store,
            &GrantId::new("g-phone").unwrap(),
            &DeviceId::new("device-phone").unwrap(),
            "Phone",
            &[Scope::WorkspaceRead].into_iter().collect(),
            &ProjectGrant::All,
            1,
        )
        .unwrap();
        let kept = reached(&data)().ok().unwrap();
        kept.set(&refresh_entry(DEVICE), &Secret::new("refresh-0"))
            .unwrap();
        Self { data, server }
    }

    fn open(&self) -> Window {
        let mut process = Command::new(std::env::current_exe().unwrap())
            .arg(WINDOW)
            .arg(&self.data)
            .env("YARDSORT_DATA_DIR", &self.data)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let said = BufReader::new(process.stdout.take().unwrap());
        Window { process, said }
    }

    /// The `n`th link is up, a device was answered on it, and it is the only one.
    fn answers_on_link(&self, n: usize, by: Holder) {
        soon(&format!("link {n}, answering a device"), || {
            let server = told(&self.server);
            server
                .links
                .get(n - 1)
                .is_some_and(|l| l.answered.is_some())
        });
        let server = told(&self.server);
        assert_eq!(server.links.len(), n, "one link each time, and no more");
        assert_eq!(holder(&self.data), Some(by));
        assert!(
            server.refused.is_empty(),
            "the sign-in was presented twice: {:?}",
            server.refused
        );
        if n == 1 {
            return;
        }
        let (before, now) = (&server.links[n - 2], &server.links[n - 1]);
        let gone = before.closed.expect("the link before is closed first");
        assert!(gone <= now.opened, "two links at once");
        let without = now.answered.unwrap() - gone;
        println!("  {by:?} answers devices {without:.0?} after the one before it went");
        assert!(without < GAP, "{without:?} without this computer");
    }

    /// No keeper is left, waiting or serving, and the last one said why. It says so once it has let
    /// go of its lock, so the lock may be free for a moment before the log has it.
    fn nobody_keeps_it(&self, why: &str) {
        soon(&format!("the keeper to go, saying {why:?}"), || {
            let lock = std::fs::File::open(self.data.join("keeper.lock"));
            holder(&self.data).is_none()
                && lock.is_ok_and(|lock| lock.try_lock().is_ok())
                && self.log().contains(why)
        });
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.data.join("remote.log")).unwrap_or_default()
    }
}

impl Drop for Computer {
    /// Whatever failed, no keeper or daemon outlives the test.
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("--- remote.log\n{}", self.log());
            let said = std::fs::read_to_string(self.data.join("keeper.log"));
            eprintln!("--- keeper.log\n{}", said.unwrap_or_default());
            let shown = std::fs::read_to_string(self.data.join("shown"));
            eprintln!("--- shown\n{}", shown.unwrap_or_default());
        }
        let _ = std::fs::write(self.data.join("keeper.newest"), "none");
        let until = Instant::now() + SOON;
        while Instant::now() < until {
            // Asked for by nobody, which a keeper cannot tell.
            let _ = std::fs::write(one_copy::request(&self.data), "");
            let lock = std::fs::File::open(self.data.join("keeper.lock"));
            if lock.map_or(true, |lock| lock.try_lock().is_ok()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Some(daemon) = yardsort_core::daemon::connect_existing(&self.data, Arc::new(|_| {}))
        {
            let _ = daemon.shutdown(true);
        }
    }
}

struct Window {
    process: Child,
    said: BufReader<std::process::ChildStdout>,
}

impl Window {
    fn says(&mut self) -> String {
        let mut line = String::new();
        self.said.read_line(&mut line).unwrap();
        line.trim().to_owned()
    }

    fn tell(&mut self, what: &str) {
        writeln!(self.process.stdin.as_mut().unwrap(), "{what}").unwrap();
    }

    fn close(mut self) {
        self.tell("close");
        assert!(self.process.wait().unwrap().success());
    }

    fn crash(mut self) {
        self.process.kill().unwrap();
        self.process.wait().unwrap();
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn soon(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + SOON;
    while !done() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn closing_crashing_and_opening_hand_the_computer_over(computer: &Computer) {
    let mut first = computer.open();
    assert_eq!(first.says(), "ours");
    computer.answers_on_link(1, Holder::App);

    first.close();
    computer.answers_on_link(2, Holder::Keeper);

    let mut second = computer.open();
    assert_eq!(second.says(), "ours");
    computer.answers_on_link(3, Holder::App);

    second.crash();
    computer.answers_on_link(4, Holder::Keeper);

    // Two at the same moment: one has the profile, the other gives way to it.
    let mut both = [computer.open(), computer.open()];
    let said = [both[0].says(), both[1].says()];
    let ours = said.iter().position(|s| s == "ours").expect("one opens");
    assert_eq!(said[1 - ours], "shown", "and only one");
    computer.answers_on_link(5, Holder::App);
    let [one, other] = both;
    drop(if ours == 0 { other } else { one });
}

/// A window that takes the profile as another closes can be ahead of the keeper waiting for it,
/// which then waits for the new window. It is the earlier build: the new window's own takes over.
fn superseded_keepers_give_way_to_the_last_windows(computer: &Computer) {
    let mut window = computer.open();
    assert_eq!(window.says(), "ours");
    computer.answers_on_link(1, Holder::App);
    let meant = || std::fs::read_to_string(computer.data.join("keeper.newest")).unwrap();
    let earlier = meant();
    window.tell("another keeper");
    soon("the second keeper to be the one meant", || {
        let now = meant();
        !now.is_empty() && now != earlier
    });
    window.close();
    computer.answers_on_link(2, Holder::Keeper);
    soon("the first keeper to say why it went", || {
        computer.log().contains("a later window's keeper")
    });
}

/// A package manager's update, opened once and closed: the database is the new build's, and an
/// earlier keeper that is still waiting must not touch it.
fn newer_databases_are_left_alone(computer: &Computer) {
    let mut window = computer.open();
    assert_eq!(window.says(), "ours");
    computer.answers_on_link(1, Holder::App);
    let database = rusqlite::Connection::open(computer.data.join("yardsort.db")).unwrap();
    database.pragma_update(None, "user_version", 9999).unwrap();
    window.close();
    computer.nobody_keeps_it("a newer Yardsort has upgraded it");
    let schema: u32 = database
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(schema, 9999);
    assert_eq!(told(&computer.server).links.len(), 1);
}

fn unshared_computers_are_not_kept(computer: &Computer) {
    let mut window = computer.open();
    assert_eq!(window.says(), "ours");
    computer.answers_on_link(1, Holder::App);
    let store = Store::open(&computer.data.join("yardsort.db")).unwrap();
    store.forget_remote_host().unwrap();
    window.close();
    computer.nobody_keeps_it("no other device may use this computer");
    assert_eq!(told(&computer.server).links.len(), 1);
}

/// Turned off in Settings → Remote, or perhaps so, in a file that cannot be read.
fn off_with_the_window_when_that_was_chosen(computer: &Computer) {
    for (n, (settings, why)) in [
        (
            "[remote]\nstay_reachable = false\n",
            "not to stay reachable",
        ),
        ("[remote", "not without its settings"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut window = computer.open();
        assert_eq!(window.says(), "ours");
        soon("the link", || told(&computer.server).links.len() == n + 1);
        std::fs::write(computer.data.join("settings.toml"), settings).unwrap();
        window.close();
        computer.nobody_keeps_it(why);
    }
    assert_eq!(told(&computer.server).links.len(), 2);
}

/// As the system starts it: the flag alone. Beside a window it has nothing to do.
fn logins_bring_the_computer_back_with_no_window(computer: &Computer) {
    let login = || {
        Command::new(std::env::current_exe().unwrap())
            .arg(keeper::FLAG)
            .env("YARDSORT_DATA_DIR", &computer.data)
            .stdin(Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut at_login = login();
    computer.answers_on_link(1, Holder::Keeper);

    let mut window = computer.open();
    assert_eq!(window.says(), "ours");
    computer.answers_on_link(2, Holder::App);
    assert!(at_login.wait().unwrap().success());

    assert!(login().wait().unwrap().success(), "a window is open");
    window.close();
    computer.answers_on_link(3, Holder::Keeper);
}

/// "Stop them", as the window closes with agents working: the daemon answers for a few seconds
/// more, so the keeper finds one that is about to be gone.
fn terminals_stopped_with_the_window_do_not_take_the_computer_offline(computer: &Computer) {
    let daemon = || {
        let found = yardsort_core::daemon::connect_existing(&computer.data, Arc::new(|_| {}));
        found.map(|client| (client.daemon_info().pid, client))
    };
    let mut window = computer.open();
    assert_eq!(window.says(), "ours");
    computer.answers_on_link(1, Holder::App);
    let (stopped, client) = daemon().unwrap();
    client.shutdown(true).unwrap();
    drop(client);
    window.close();
    soon("a daemon of the keeper's own", || {
        daemon().is_some_and(|(pid, _)| pid != stopped)
    });
    let links = || told(&computer.server).links.len();
    soon("the computer to be back with it", || {
        let server = told(&computer.server);
        let last = server.links.last().unwrap();
        server.links.len() >= 2 && last.closed.is_none() && last.answered.is_some()
    });
    assert!(links() <= 3, "it does not go round and round");
    assert_eq!(holder(&computer.data), Some(Holder::Keeper));
}

/// The credential the keeper has just spent is replaced by the answer on its way. Cut short, the
/// window would present the spent one, and this server signs a computer out for that.
fn refreshes_under_way_are_finished_before_the_window_has_the_sign_in(computer: &Computer) {
    let mut first = computer.open();
    assert_eq!(first.says(), "ours");
    computer.answers_on_link(1, Holder::App);
    told(&computer.server).slow = Duration::from_millis(1500);
    first.close();
    soon("the keeper to refresh", || {
        told(&computer.server).refreshing > 0
    });
    let mut second = computer.open();
    assert_eq!(second.says(), "ours");
    soon("the window's link", || {
        let server = told(&computer.server);
        server.links.last().unwrap().closed.is_none() && server.links.len() == 2
    });
    assert_eq!(told(&computer.server).refused, Vec::<String>::new());
    assert_eq!(holder(&computer.data), Some(Holder::App));
}

fn signed_out_at_the_server_the_keeper_goes(computer: &Computer) {
    let mut window = computer.open();
    assert_eq!(window.says(), "ours");
    computer.answers_on_link(1, Holder::App);
    told(&computer.server).signed_out = true;
    window.close();
    computer.nobody_keeps_it("signed out at the server");
}

/// Says so, waits for a yes, and says so again. It needs no agent and no program.
const RELEASE: &str = "id: release
name: Release
version: 1
trigger:
  kind: manual
steps:
  - id: before
    action: notify
    title: before the yes
  - id: sign-off
    needs: [before]
    action: approve
    prompt: Ship it?
  - id: after
    needs: [sign-off]
    action: notify
    title: after the yes
";

/// Ends by itself, at once.
const PING: &str = "id: ping
name: Ping
version: 1
trigger:
  kind: manual
steps:
  - id: tell
    action: notify
    title: ping
";

/// Queues what needs no agent and no pull request, as `ys` does.
struct NoAgents;

impl runs::Look for NoAgents {
    fn harness(&self, _: &str) -> Result<String, String> {
        Err("No agents here.".into())
    }

    fn pull_request(&self, _: &WorkspaceRow) -> Result<Option<PullRequest>, String> {
        Ok(None)
    }
}

/// A workspace on this computer, and the workflow in it that waits for a person.
struct Work {
    store: Store,
    data: PathBuf,
    workspace: String,
}

impl Work {
    fn on(computer: &Computer) -> Self {
        let data = computer.data.clone();
        let project = data.parent().unwrap().join("project");
        std::fs::create_dir(&project).unwrap();
        std::fs::create_dir(data.join("workflows")).unwrap();
        std::fs::write(data.join("workflows/release.yaml"), RELEASE).unwrap();
        std::fs::write(data.join("workflows/ping.yaml"), PING).unwrap();
        // On Linux the code is left out of the notification unless this says otherwise.
        std::fs::write(
            data.join("settings.toml"),
            "[workflows]\napproval_code_in_notification = true\n",
        )
        .unwrap();
        let store = Store::open(&data.join("yardsort.db")).unwrap();
        store
            .add_project("project", &project.to_string_lossy())
            .unwrap();
        let workspace = store.workspaces().unwrap().remove(0).id;
        Self {
            store,
            data,
            workspace,
        }
    }

    fn queue(&self, workflow_id: &str) -> String {
        let request = runs::Request {
            workflow_id,
            workspace_id: &self.workspace,
            inputs: &std::collections::BTreeMap::new(),
            requested_by: "cli",
            unattended: false,
            origin_record: None,
            depth: 0,
            event: None,
            tracked: None,
        };
        runs::queue(&self.store, &self.data, &request, &NoAgents).unwrap()
    }

    /// The lines `who` has shown with `what` in them.
    fn shown(&self, who: &str, what: &str) -> Vec<String> {
        let all = std::fs::read_to_string(self.data.join("shown")).unwrap_or_default();
        all.lines()
            .filter(|line| line.starts_with(who) && line.contains(what))
            .map(str::to_owned)
            .collect()
    }

    fn status(&self, run: &str) -> String {
        self.store.workflow_run(run).unwrap().unwrap().status
    }
}

fn work_goes_on_whoever_has_the_profile(computer: &Computer) {
    let work = Work::on(computer);
    assert!(!carried_out(&computer.data), "nobody is there");
    let mut window = computer.open();
    assert_eq!(window.says(), "ours");
    let begun = work.queue("release");
    soon("the window to ask for a yes", || {
        work.shown("window", "Ship it?").len() == 1
    });
    assert_eq!(work.shown("window", "before the yes").len(), 1);

    window.crash();
    soon("the keeper to carry work out", || {
        holder(&computer.data) == Some(Holder::Keeper) && carried_out(&computer.data)
    });
    // The window's code died with it: the keeper shows one of its own, and it is the one that works.
    soon("the keeper to ask for the yes", || {
        work.shown("keeper", "Your code is").len() == 1
    });
    let asked = work.shown("keeper", "Your code is").remove(0);
    let code = asked.split("Your code is ").nth(1).unwrap();
    let code = code.split(['.', ' ']).next().unwrap();
    let written = waits::decide_with_code(
        &work.store,
        &begun,
        "sign-off",
        "approved",
        None,
        "cli",
        code,
    )
    .unwrap();
    assert_eq!(
        yardsort_core::workflow::approval_refusal(&written, &begun, "sign-off"),
        None
    );
    soon("the run to end", || work.status(&begun) == "succeeded");
    assert_eq!(work.shown("keeper", "after the yes").len(), 1);

    // Begun with no window at all, and found by the next one.
    let queued = work.queue("release");
    soon("the keeper to begin the second run", || {
        work.shown("keeper", "before the yes").len() == 1
    });
    let mut second = computer.open();
    assert_eq!(second.says(), "ours");
    soon("the window to ask for the second yes", || {
        work.shown("window", "Your code is").len() == 2
    });
    assert_eq!(work.shown("", "before the yes").len(), 2, "no step twice");
    assert_eq!(work.shown("", "after the yes").len(), 1);
    assert_eq!(work.status(&queued), "running");
}

/// Its devices may not use it: it is there for the work, and for as long as there is some.
fn runs_under_way_keep_it_with_no_device_let_in(computer: &Computer) {
    let work = Work::on(computer);
    work.store.forget_remote_host().unwrap();
    let mut window = computer.open();
    assert_eq!(window.says(), "ours");
    let run = work.queue("release");
    soon("the window to ask", || {
        work.shown("window", "Your code is").len() == 1
    });
    window.close();
    soon("the keeper to ask", || {
        work.shown("keeper", "Your code is").len() == 1
    });
    assert!(carried_out(&computer.data));
    // Longer than it takes to look for work.
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(holder(&computer.data), Some(Holder::Keeper));
    work.store.cancel_under_way("No more of it.").unwrap();
    assert_eq!(work.status(&run), "cancelled");
    computer.nobody_keeps_it("and it has no work to carry out");
    assert_eq!(told(&computer.server).links.len(), 0, "nothing reached it");
}

/// A pass that will not end is given a few seconds, and the window then has the profile. The keeper is
/// gone by then, and all its threads with it: it would carry the same work out beside the window.
fn held_up_passes_end_with_their_keeper(computer: &Computer) {
    let work = Work::on(computer);
    let mut window = computer.open();
    assert_eq!(window.says(), "ours");
    let held = computer.data.join("held");
    std::fs::write(&held, "").unwrap();
    window.close();
    soon("the keeper to carry work out", || {
        holder(&computer.data) == Some(Holder::Keeper) && carried_out(&computer.data)
    });
    let run = work.queue("ping");
    soon("the keeper to begin it", || work.status(&run) == "running");
    // Into the step that is held up.
    std::thread::sleep(Duration::from_millis(500));
    let mut second = computer.open();
    assert_eq!(second.says(), "ours");
    std::fs::remove_file(&held).unwrap();
    // A step cut off in the middle is not done again: it may have been done.
    soon("the window to end it", || work.status(&run) == "failed");
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(work.shown("keeper", "ping").len(), 0, "it was gone");
    assert!(!computer.data.join("stayed").exists(), "it went at once");
}

/// Turned off in Settings → General: the devices reach it, and what is under way waits.
fn turned_off_work_waits_for_a_window(computer: &Computer) {
    let work = Work::on(computer);
    let settings = computer.data.join("settings.toml");
    let on = std::fs::read_to_string(&settings).unwrap();
    let mut window = computer.open();
    assert_eq!(window.says(), "ours");
    computer.answers_on_link(1, Holder::App);
    std::fs::write(
        &settings,
        format!("[general]\nrun_when_closed = false\n{on}"),
    )
    .unwrap();
    window.close();
    computer.answers_on_link(2, Holder::Keeper);
    assert!(!carried_out(&computer.data), "`ys` queues nothing for it");
    let run = work.queue("ping");
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(work.status(&run), "queued");
    let mut second = computer.open();
    assert_eq!(second.says(), "ours");
    soon("the window to run it", || work.status(&run) == "succeeded");
}

/// Two schedules, each due in the very moment one holder goes and the next has yet to come.
fn times_that_come_as_the_profile_changes_hands_fire_once(computer: &Computer) {
    let work = Work::on(computer);
    let due_in = |ms: i64| {
        let at = yardsort_core::store::now_ms() + ms;
        let draft = Draft {
            name: None,
            target: ScheduleTarget::Workflow,
            target_id: "ping",
            workspace_id: &work.workspace,
            new_workspace: None,
            inputs: &std::collections::BTreeMap::new(),
            spec: &ScheduleSpec::Once { at },
            missed: IfMissed::Skip,
            notify: ScheduleNotify::Never,
        };
        let now = yardsort_core::schedule::clock::now();
        let added =
            yardsort_core::schedule::add(&work.store, &work.data, &NoAgents, &draft, "cli", &now);
        (added.unwrap().id, at)
    };
    let until = |at: i64| {
        let left = at - yardsort_core::store::now_ms();
        std::thread::sleep(Duration::from_millis(left.max(0) as u64));
    };
    let fired_once = |schedule: &str, runs: usize| {
        soon("the schedule to fire", || {
            !work.store.schedule_runs(schedule, 9).unwrap().is_empty()
        });
        // Long enough for whoever has it now to fire it again, if it would.
        std::thread::sleep(Duration::from_millis(2500));
        let fired = work.store.schedule_runs(schedule, 9).unwrap();
        let outcomes: Vec<_> = fired.iter().map(|run| run.outcome.as_str()).collect();
        assert_eq!(outcomes, ["started"], "{:?}", fired[0].note);
        assert_eq!(work.store.workflow_runs(None, 9).unwrap().len(), runs);
        assert_eq!(work.shown("", "ping").len(), runs);
    };

    let mut window = computer.open();
    assert_eq!(window.says(), "ours");
    let (closing, at) = due_in(1200);
    until(at - 20);
    window.close();
    fired_once(&closing, 1);
    assert_eq!(holder(&computer.data), Some(Holder::Keeper));

    let (opening, at) = due_in(1200);
    until(at - 50);
    let mut window = computer.open();
    assert_eq!(window.says(), "ours");
    fired_once(&opening, 2);
    assert_eq!(holder(&computer.data), Some(Holder::App));
}
