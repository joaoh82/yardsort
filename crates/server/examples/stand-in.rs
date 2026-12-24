//! A server, an identity provider and a host on this machine, for clients written in other
//! languages to test against: the TypeScript protocol client (`packages/remote-client`) and the
//! phone app's logic (`apps/mobile/test/lib`) run it.
//!
//! ```text
//! cargo run -q -p yardsort-server --example stand-in
//! ```
//!
//! It starts the server on a free loopback port with its records in memory, beside the stand-in
//! identity provider the server's own tests use, which signs whoever comes to it in at once. Then
//! it signs a host in, registers it, connects it to the relay with the app's own connector, and
//! serves a throwaway workspace with one program in a real terminal, which prints back every line
//! typed into it (`got:` in front). A device's sign-in can come back to `yardsort://signed-in`, the
//! app's own redirect, whose code a test reads from the server's last redirect without a browser,
//! or to a loopback address, as a tool on a computer does.
//!
//! The first line on stdout says where everything is:
//!
//! ```text
//! {"ready":{"server":"http://127.0.0.1:…/","host":"…","hostName":"Stand-in host"}}
//! ```
//!
//! After that it reads one command per line on stdin and answers each with one line,
//! `{"ok":…}` or `{"error":"…"}`. The commands are what the person at the host would do:
//!
//! - `{"op":"offer"}`: a pairing code, its secret and the link a QR code carries.
//! - `{"op":"pending"}`: the first grant waiting for an answer, within ten seconds.
//! - `{"op":"approve","grant":…,"scopes":[…]}`: let it in, kept here first as the app does.
//!   Without `scopes`, with everything it asked for.
//! - `{"op":"deny","grant":…}` and `{"op":"revoke","grant":…}`.
//! - `{"op":"run"}`: start a short program in the workspace and record it, for activity.
//! - `{"op":"typed"}`: the lines the program printed back.
//! - `{"op":"typeHere","text":…}`: type into the program as the person at the computer does.
//! - `{"op":"note","text":…}`: write an approved memory note in the workspace's project.
//! - `{"op":"conversation","title":…}`: record a conversation in the workspace by that title,
//!   started with it as its first message, on the program's terminal.
//! - `{"op":"agentFinished"}`: the agent of the conversation on the program's terminal went quiet
//!   after working: a row in the host's Notifications list, which it keeps as the app does.
//!   Answers whether the list changed.
//! - `{"op":"agentWaits"}`: that agent asks for a permission, as its hook reports it: a row of
//!   the list that needs its person. Answers whether there is a conversation to have asked.
//! - `{"op":"signInAs","subject":…}`: whom the provider signs in from now on, for a second
//!   account. Everyone is `someone` until then.
//! - `{"op":"removeHost"}`: take the host off the account.
//! - `{"op":"hostOffline"}` and `{"op":"hostOnline"}`: the host drops its link to the relay, and
//!   makes it again, as a computer asleep and awake does.
//! - `{"op":"agentAsks"}`: the host tells the phone an agent on the program's terminal asked for a
//!   permission, as the core does when an agent's hook says so. Answers with the notice's id.
//! - `{"op":"pushes"}`: what the server handed to the push provider so far, each the alert's JSON
//!   as APNs or FCM would have been given it. No phone is reached: the provider only records.
//!
//! With `YARDSORT_STAND_IN_PUSHES` naming a file, each of those alerts is also appended to it, one
//! JSON line each, for a test that cannot send commands (35 §20).
//!
//! With `YARDSORT_STAND_IN_LOGS=1`, what the server and the host log goes to stderr: every level
//! of Yardsort's own crates, and the server's default for the rest. The leak tests read it for what
//! a person typed (35 §19). Any other value is a filter of its own, as `RUST_LOG` would be.
//!
//! With `YARDSORT_ENTITLEMENTS_URL` set, the server asks the entitlements service there, as a
//! managed server does (`yardsort_server::entitlements`), and sends it
//! `YARDSORT_ENTITLEMENTS_TOKEN` when that is set too. Unset, everything is allowed.
//!
//! With `YARDSORT_STAND_IN_DEMO=1`, it is dressed for the stores' screenshots
//! (`apps/mobile/scripts/store-shots.ts`): the host is a "Workstation" with made-up projects and
//! workspaces, and its terminal shows an agent's finished turn instead of printing lines back. No
//! test uses it; nothing in it is real.
//!
//! It stops when stdin closes, so a test that dies takes it with it. Nothing here is a secret
//! worth keeping: the server, its keys and its accounts last as long as the process.

use std::collections::BTreeSet;
use std::io::BufRead;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pty_host::{LaunchPlan, Numbered, PtyHost, SessionId, SessionState, TerminalHost};
use remote_client::{Client, Session};
use remote_host::{Access, AccessError, AccessFuture, Connector, Serving, Status};
use remote_proto::account::{DeviceKind, Secret};
use remote_proto::pairing::{GrantDecision, GrantState, HostRegistration, HostSummary};
use remote_proto::{GrantId, ProjectGrant, Scope};
use serde_json::{json, Value};
use yardsort_core::git::Git;
use yardsort_core::remote::serve::Context;
use yardsort_core::remote::HostIdentity;
use yardsort_core::store::Store;
use yardsort_server::push::{alert_json, BoxFuture, PushMessage, PushOutcome, PushProvider};
use yardsort_server::records::MemoryRecords;

#[allow(dead_code)]
#[path = "../tests/common/idp.rs"]
mod idp;
#[allow(dead_code)]
#[path = "../tests/common/served.rs"]
mod served;

#[tokio::main]
async fn main() -> Result<(), String> {
    if let Ok(asked) = std::env::var("YARDSORT_STAND_IN_LOGS") {
        let filter = match asked.as_str() {
            "1" => {
                "info,yardsort_server=trace,yardsort_core=trace,remote_host=trace,\
                    remote_client=trace,remote_proto=trace,pty_host=trace"
            }
            other => other,
        };
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(std::io::stderr)
            .with_env_filter(tracing_subscriber::EnvFilter::new(filter))
            .init();
    }
    // Every client of the stand-in comes from this machine's one address, so the limits per
    // address are raised past what a test run asks. The server's own tests hold it to them.
    let generous = 10_000;
    let pushes = Arc::new(Pushes::default());
    let served = served::Served::start_allowing_notifying(
        MemoryRecords::default(),
        yardsort_server::http::Options {
            client_ip_header: None,
            logins_per_minute: generous,
            tokens_per_minute: generous,
            offers_per_minute: generous,
            pairings_per_minute: generous,
            access_per_minute: generous,
            tickets_per_minute: generous,
            notices_per_minute: generous,
            sync_per_minute: generous,
            operator_per_minute: generous,
        },
        yardsort_server::relay::Relay::default(),
        yardsort_server::config::DEFAULT_DEVICE_REDIRECTS
            .iter()
            .map(|r| (*r).to_owned())
            .collect(),
        Arc::clone(&pushes) as Arc<dyn PushProvider>,
        entitlements()?,
    )
    .await;
    let demo = std::env::var_os("YARDSORT_STAND_IN_DEMO").is_some();
    let host_name = if demo { DEMO_HOST } else { "Stand-in host" };
    let credentials = served.sign_in("someone", host_name, DeviceKind::Host).await;
    let client = Client::new(served.base.as_str()).map_err(|e| e.to_string())?;
    let session = Arc::new(tokio::sync::Mutex::new(Session::new(
        client.clone(),
        credentials,
    )));
    let shared = Shared(Arc::clone(&session));
    let host = client
        .register_host(
            &shared.now().await?,
            &HostRegistration {
                host: None,
                name: host_name.into(),
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    let here = Here::new(&host, demo)?;
    if demo {
        here.converse(DEMO_ASKED)?;
    }
    let mut connector = Some(connect(&host, &session, &here).await?);
    say(json!({"ready": {
        "server": served.base.as_str(),
        "host": host.id,
        "hostName": host.name,
    }}));

    let (lines, mut commands) = tokio::sync::mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    while let Some(line) = commands.recv().await {
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(command) if command["op"] == "hostOffline" => {
                if let Some(connector) = connector.take() {
                    connector.stop().await;
                }
                seen_offline(&client, &shared, &host)
                    .await
                    .map(|()| Value::Null)
            }
            Ok(command) if command["op"] == "hostOnline" => {
                if connector.is_none() {
                    match connect(&host, &session, &here).await {
                        Ok(again) => {
                            connector = Some(again);
                            Ok(Value::Null)
                        }
                        Err(error) => Err(error),
                    }
                } else {
                    Ok(Value::Null)
                }
            }
            Ok(command) if command["op"] == "pushes" => Ok(json!(pushes.sent())),
            Ok(command) => obey(&served, &client, &shared, &host, &here, &command).await,
            Err(e) => Err(format!("not a command: {e}")),
        };
        say(match answer {
            Ok(value) => json!({ "ok": value }),
            Err(error) => json!({ "error": error }),
        });
    }
    if let Some(connector) = connector {
        connector.stop().await;
    }
    here.stop();
    Ok(())
}

/// The host's link to the relay, once it is up.
async fn connect(
    host: &HostSummary,
    session: &Arc<tokio::sync::Mutex<Session>>,
    here: &Arc<Here>,
) -> Result<Connector, String> {
    let connector = Connector::start(
        host.id.clone(),
        Arc::new(Shared(Arc::clone(session))),
        Arc::clone(here) as Arc<dyn Serving>,
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while !matches!(connector.status(), Status::Connected { .. }) {
        if tokio::time::Instant::now() > deadline {
            return Err(format!(
                "not connected to the relay: {:?}",
                connector.status()
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(connector)
}

/// Until the server says the host is offline, which it does a moment after the link is dropped.
async fn seen_offline(client: &Client, shared: &Shared, host: &HostSummary) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let page = client
            .hosts(&shared.now().await?)
            .await
            .map_err(|e| e.to_string())?;
        if !page
            .hosts
            .iter()
            .any(|h| h.id == host.id && h.online == Some(true))
        {
            return Ok(());
        }
        if tokio::time::Instant::now() > deadline {
            return Err("the server still says the host is online".into());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The push provider: it records each alert and sends nothing anywhere.
#[derive(Default)]
struct Pushes(Mutex<Vec<Value>>);

impl Pushes {
    fn sent(&self) -> Vec<Value> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

impl PushProvider for Pushes {
    fn send(&self, message: PushMessage) -> BoxFuture<'_, PushOutcome> {
        let alert = alert_json(&message);
        if let Ok(path) = std::env::var("YARDSORT_STAND_IN_PUSHES") {
            use std::io::Write;
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let _ = writeln!(file, "{alert}");
            }
        }
        if let Ok(value) = serde_json::from_str(&alert) {
            self.0.lock().unwrap_or_else(|p| p.into_inner()).push(value);
        }
        Box::pin(async { PushOutcome::Sent })
    }
}

fn say(line: Value) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

async fn obey(
    served: &served::Served,
    client: &Client,
    shared: &Shared,
    host: &HostSummary,
    here: &Arc<Here>,
    command: &Value,
) -> Result<Value, String> {
    let fail = |e: remote_client::ClientError| e.to_string();
    let grant = || -> Result<GrantId, String> {
        command["grant"]
            .as_str()
            .and_then(|g| GrantId::new(g).ok())
            .ok_or_else(|| "name the grant".to_owned())
    };
    match command["op"].as_str().unwrap_or_default() {
        "offer" => {
            let offer = client
                .offer(&shared.now().await?, &host.id)
                .await
                .map_err(fail)?;
            let mut link = url::Url::parse("yardsort://pair").map_err(|e| e.to_string())?;
            link.query_pairs_mut()
                .append_pair("server", served.base.as_str())
                .append_pair("secret", offer.secret.expose());
            Ok(json!({
                "code": offer.code.expose(),
                "secret": offer.secret.expose(),
                "link": link.as_str(),
                "expiresInMs": offer.expires_in_ms,
            }))
        }
        "pending" => {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            loop {
                let page = client
                    .host_grants(&shared.now().await?, &host.id)
                    .await
                    .map_err(fail)?;
                if let Some(asked) = page
                    .grants
                    .into_iter()
                    .find(|g| g.state == GrantState::Pending)
                {
                    return serde_json::to_value(asked).map_err(|e| e.to_string());
                }
                if tokio::time::Instant::now() > deadline {
                    return Err("nobody asked".into());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        "approve" => {
            let grant = grant()?;
            let access = shared.now().await?;
            let asked = client.grant(&access, &grant).await.map_err(fail)?;
            let scopes: BTreeSet<Scope> = match command.get("scopes") {
                Some(scopes) => {
                    serde_json::from_value(scopes.clone()).map_err(|e| e.to_string())?
                }
                None => asked.requested.clone(),
            };
            let decision = GrantDecision {
                scopes,
                projects: ProjectGrant::All,
            };
            // Kept here first, as the app keeps what its person approved: the device may come
            // through the relay the moment the server says yes.
            here.let_in(&asked, &decision)?;
            let given = client
                .decide(&access, &grant, Some(&decision))
                .await
                .map_err(fail)?;
            serde_json::to_value(given).map_err(|e| e.to_string())
        }
        "deny" => {
            let given = client
                .decide(&shared.now().await?, &grant()?, None)
                .await
                .map_err(fail)?;
            serde_json::to_value(given).map_err(|e| e.to_string())
        }
        "revoke" => {
            client
                .revoke_grant(&shared.now().await?, &grant()?)
                .await
                .map_err(fail)?;
            Ok(Value::Null)
        }
        "run" => {
            here.run_briefly()?;
            Ok(Value::Null)
        }
        "typed" => Ok(json!(here.typed())),
        "typeHere" => {
            let text = command["text"].as_str().ok_or("say what is typed")?;
            here.terminals
                .write(&here.program, text.as_bytes())
                .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "note" => {
            let text = command["text"].as_str().ok_or("say what the note says")?;
            yardsort_core::memory::write(&here.store, &here.project, text)
                .map_err(|e| e.message)?;
            Ok(Value::Null)
        }
        "conversation" => {
            let title = command["title"].as_str().ok_or("say what it is called")?;
            here.converse(title)?;
            Ok(Value::Null)
        }
        "agentFinished" => {
            // The agent of the conversation on the program's terminal went quiet after a
            // stretch of work, as the terminals tell the list.
            let listed = yardsort_core::notifications::settled_terminal(
                &here.store,
                &here.program.0,
                12 * 60_000,
                yardsort_core::store::now_ms(),
            )
            .map_err(|e| e.to_string())?;
            Ok(json!(listed))
        }
        "agentWaits" => Ok(json!(here.agent_waits()?)),
        "signInAs" => {
            let subject = command["subject"]
                .as_str()
                .ok_or("name the subject")?
                .to_owned();
            served.idp.with(|s| s.subject = subject);
            Ok(Value::Null)
        }
        "agentAsks" => {
            static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let receipt = client
                .submit_notice(
                    &shared.now().await?,
                    &remote_proto::notify::NoticeSubmission {
                        event_key: format!("agent:stand-in:{n}"),
                        category: remote_proto::notify::NoticeCategory::Agent,
                        kind: "approval".into(),
                        run_id: None,
                        step_id: None,
                        workspace_id: Some(here.workspace.clone()),
                        terminal_id: Some(here.program.0.clone()),
                    },
                )
                .await
                .map_err(fail)?;
            Ok(json!(receipt.id))
        }
        "removeHost" => {
            client
                .remove_host(&shared.now().await?, &host.id)
                .await
                .map_err(fail)?;
            Ok(Value::Null)
        }
        other => Err(format!("no such command: {other:?}")),
    }
}

/// The host's session, shared between the commands and the connector.
struct Shared(Arc<tokio::sync::Mutex<Session>>);

impl Shared {
    async fn now(&self) -> Result<Secret, String> {
        self.0
            .lock()
            .await
            .access(|_| Ok(()))
            .await
            .map_err(|e| e.to_string())
    }
}

impl Access for Shared {
    fn access(&self) -> AccessFuture<'_> {
        Box::pin(async move {
            let mut session = self.0.lock().await;
            let access = session
                .access(|_| Ok(()))
                .await
                .map_err(|e| AccessError::Unavailable(e.to_string()))?;
            Ok((session.client.clone(), access))
        })
    }
}

/// The host's records and terminals.
struct Here {
    _dir: tempfile::TempDir,
    store: Store,
    git: Git,
    terminals: PtyHost,
    identity: HostIdentity,
    program: SessionId,
    project: String,
    workspace: String,
    seen: Arc<Mutex<String>>,
    /// Its Notifications list, kept as the app and a host with no window keep theirs.
    notifications: yardsort_core::notifications::Keeper,
    /// The newest conversation's record, and how many events were recorded for any.
    conversation: Mutex<Option<String>>,
    events: std::sync::atomic::AtomicU64,
}

impl Here {
    /// A throwaway workspace with one program in it, watched from here. Dressed for the stores'
    /// screenshots when `demo`: more projects and workspaces, and an agent's turn on screen.
    fn new(host: &HostSummary, demo: bool) -> Result<Arc<Self>, String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let store = Store::open(&dir.path().join("yardsort.db")).map_err(|e| e.to_string())?;
        let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let (project_name, workspace_name, branch) = if demo {
            ("storefront", "checkout-redesign", Some("checkout-redesign"))
        } else {
            ("demo", "work", None)
        };
        if demo {
            demo_git(
                &at(project_name),
                Some((workspace_name, &at(&format!("{project_name}-wt")))),
            )?;
        }
        let project = store
            .add_project(project_name, &at(project_name))
            .map_err(|e| e.to_string())?;
        let workspace = store
            .add_worktree(
                &project.id,
                workspace_name,
                &at(&format!("{project_name}-wt")),
                branch,
                branch.map(|_| "main"),
            )
            .map_err(|e| e.to_string())?;
        if demo {
            for (name, workspaces) in DEMO_PROJECTS {
                demo_git(&at(name), None)?;
                let id = if *name == project_name {
                    project.id.clone()
                } else {
                    store
                        .add_project(name, &at(name))
                        .map_err(|e| e.to_string())?
                        .id
                };
                for workspace in *workspaces {
                    demo_git(
                        &at(name),
                        Some((workspace, &at(&format!("{name}-{workspace}")))),
                    )?;
                    store
                        .add_worktree(
                            &id,
                            workspace,
                            &at(&format!("{name}-{workspace}")),
                            Some(workspace),
                            Some("main"),
                        )
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        let terminals = PtyHost::new(Arc::new(|_| {}));
        let plan = if demo && !cfg!(windows) {
            demo_turn(&workspace.id)
        } else {
            echo_lines(&workspace.id)
        };
        let program = terminals.spawn(plan).map_err(|e| e.to_string())?;
        let seen = Arc::new(Mutex::new(String::new()));
        let watching = Arc::clone(&seen);
        // Watched, not attached as a terminal: a terminal is the one left to answer the
        // program's queries, and on Windows ConPTY waits on its first one until answered.
        terminals
            .attach_numbered(
                &program.id,
                Box::new(move |item| {
                    if let Numbered::Output { bytes, .. } = item {
                        watching
                            .lock()
                            .unwrap()
                            .push_str(&String::from_utf8_lossy(bytes));
                    }
                    true
                }),
            )
            .map_err(|e| e.to_string())?;
        let notifications = yardsort_core::notifications::Keeper::new(|| {});
        // Its first look, at a store with nothing recorded: what agents report after is news.
        notifications.read_events(&store);
        Ok(Arc::new(Self {
            _dir: dir,
            store,
            git: yardsort_core::git::testing::git(),
            terminals,
            identity: HostIdentity {
                id: host.id.clone(),
                name: host.name.clone(),
            },
            program: program.id,
            project: project.id,
            workspace: workspace.id,
            seen,
            notifications,
            conversation: Mutex::new(None),
            events: std::sync::atomic::AtomicU64::new(0),
        }))
    }

    /// Keep what this host approves for the device that asked.
    fn let_in(
        &self,
        asked: &remote_proto::pairing::GrantSummary,
        decision: &GrantDecision,
    ) -> Result<(), String> {
        yardsort_core::remote::host::keep_approved(
            &self.store,
            &asked.id,
            &asked.device,
            &asked.device_name,
            &decision.scopes,
            &decision.projects,
            0,
        )
        .map_err(|e| e.to_string())
    }

    /// The lines the program printed back.
    fn typed(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap()
            .split(['\r', '\n'])
            .filter_map(|l| l.find("got:").map(|at| l[at + 4..].to_owned()))
            .collect()
    }

    /// Start a short program in the workspace, and record its start and its exit as the app's
    /// launcher does.
    fn run_briefly(self: &Arc<Self>) -> Result<(), String> {
        use yardsort_core::activity::{
            record_exit, Continuation, ExitFacts, LaunchedBy, Recorder, RunDraft, RunKind, Via,
        };
        let draft = RunDraft {
            workspace_id: self.workspace.clone(),
            session_id: None,
            kind: RunKind::Shell,
            harness_id: None,
            harness_session_id: None,
            model: None,
            effort: None,
            program: "sh".into(),
            continuation: Continuation::Fresh,
        };
        let recorder = Recorder::new(&self.store, &Default::default(), LaunchedBy::App);
        let run = recorder.begin(&draft);
        let plan = if cfg!(windows) {
            ("cmd.exe", "/C", "ping -n 2 127.0.0.1 > NUL")
        } else {
            ("/bin/sh", "-c", "sleep 1")
        };
        let info = self
            .terminals
            .spawn(LaunchPlan {
                program: plan.0.into(),
                args: vec![plan.1.into(), plan.2.into()],
                ..echo_lines(&self.workspace)
            })
            .map_err(|e| e.to_string())?;
        if let Some(run) = &run {
            recorder.spawned(run, &draft, &info.id.0, None);
        }
        let here = Arc::clone(self);
        std::thread::spawn(move || {
            for _ in 0..100 {
                if let Ok(SessionState::Exited { exit }) =
                    here.terminals.info(&info.id).map(|i| i.state)
                {
                    record_exit(&here.store, &info.id.0, &ExitFacts::from(&exit), Via::Live);
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        Ok(())
    }

    /// A conversation in the workspace, as a harness's launch records one, on the program's
    /// terminal.
    fn converse(&self, title: &str) -> Result<(), String> {
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let record = format!("rec-stand-in-{n}");
        self.store
            .add_session(&yardsort_core::store::NewSession {
                id: &record,
                workspace_id: &self.workspace,
                harness_id: "claude",
                title,
                pty_session_id: &self.program.0,
                prompt: Some(title),
                ..Default::default()
            })
            .map_err(|e| e.to_string())?;
        // Its run, as the launcher records one: what the agent's hook events are told under.
        let run = format!("run-{record}");
        self.store
            .add_run(&yardsort_core::store::NewRun {
                id: &run,
                workspace_id: &self.workspace,
                session_id: Some(&record),
                kind: "harness",
                harness_id: Some("claude"),
                harness_session_id: None,
                launched_by: "app",
            })
            .map_err(|e| e.to_string())?;
        self.store
            .run_spawned(&run, &self.program.0)
            .map_err(|e| e.to_string())?;
        *self.conversation.lock().unwrap() = Some(record);
        Ok(())
    }

    /// The newest conversation's agent asks for a permission, as its hook would report it, and
    /// the list reads that. False with no conversation.
    fn agent_waits(&self) -> Result<bool, String> {
        let Some(record) = self.conversation.lock().unwrap().clone() else {
            return Ok(false);
        };
        let n = self
            .events
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.store
            .add_event(&yardsort_core::store::NewEvent {
                id: &format!("event-stand-in-{n}"),
                schema_version: yardsort_core::activity::SCHEMA_VERSION,
                workspace_id: &self.workspace,
                session_id: Some(&record),
                run_id: Some(&format!("run-{record}")),
                occurred_at: yardsort_core::store::now_ms(),
                kind: "approval.requested",
                producer: "claude",
                method: "hook",
                fidelity: "exact",
                source_key: None,
                privacy_class: yardsort_core::activity::PRIVACY_METADATA,
                payload: "{}",
            })
            .map_err(|e| e.to_string())?;
        self.notifications.read_events(&self.store);
        Ok(true)
    }

    fn stop(&self) {
        let _ = self.terminals.kill(&self.program);
    }
}

impl Serving for Here {
    fn with(&self, f: &mut dyn FnMut(&Context<'_>)) {
        f(&Context {
            store: &self.store,
            git: &self.git,
            terminals: &self.terminals,
            host: &self.identity,
            interactive: self.terminals.shares_control(),
            // Its workspace is no repository, and nothing here is an agent: starting is the
            // core's to test (`remote::serve::tests::start`).
            starting: None,
            workflow: None,
            conversations: None,
            tests: None,
            pulls: None,
            notifications: Some(&self.notifications),
        });
    }
}

/// The demo's computer, projects and the workspaces beside the one with a terminal.
const DEMO_HOST: &str = "Workstation";
const DEMO_ASKED: &str = "Line up the checkout summary's totals";
const DEMO_PROJECTS: &[(&str, &[&str])] = &[
    ("storefront", &["cart-totals", "gift-cards"]),
    ("api", &["rate-limits", "webhooks-retry"]),
    ("docs-site", &["search-index"]),
];

/// A demo project's repository at `root`, made once with one commit on `main`, and a worktree on
/// a branch of its own when `worktree` names one, so each workspace has a folder and a branch.
fn demo_git(root: &str, worktree: Option<(&str, &str)>) -> Result<(), String> {
    let git = |args: &[&str]| -> Result<(), String> {
        let done = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Demo",
                "-c",
                "user.email=demo@example.com",
                "-C",
                root,
            ])
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if done.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&done.stderr).into_owned())
        }
    };
    if !std::path::Path::new(root).join(".git").exists() {
        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
        git(&["init", "-q", "-b", "main"])?;
        std::fs::write(
            std::path::Path::new(root).join("README.md"),
            "A demo project.\n",
        )
        .map_err(|e| e.to_string())?;
        git(&["add", "README.md"])?;
        git(&["commit", "-q", "-m", "Start"])?;
    }
    if let Some((branch, path)) = worktree {
        git(&["worktree", "add", "-q", "-b", branch, path])?;
    }
    Ok(())
}

/// An agent's finished turn, as a terminal shows one, then quiet: what the demo's screenshots
/// show. Made up, and drawn by no real program.
fn demo_turn(workspace: &str) -> LaunchPlan {
    let script = r#"stty -echo
cat <<'TURN'
storefront · checkout-redesign

> Line up the checkout summary's totals, tax and shipping

  Read    src/checkout/Summary.tsx
  Read    src/checkout/totals.ts
  Edit    src/checkout/Summary.tsx   +48 −21
  Run     bun test checkout

  ✓ totals add tax after discounts
  ✓ shipping is free over the threshold
  ✓ the summary lines up at every width
  3 passed (412 ms)

  Subtotal, discount, tax and shipping now sit in one
  aligned column, and the total is bold. Shall I open
  a pull request?

TURN
exec cat > /dev/null"#;
    LaunchPlan {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        ..echo_lines(workspace)
    }
}

/// Prints back every line it reads, `got:` in front.
fn echo_lines(workspace: &str) -> LaunchPlan {
    let (program, args): (&str, Vec<String>) = if cfg!(windows) {
        (
            "powershell.exe",
            vec![
                "-NoProfile".into(),
                "-Command".into(),
                "while ($true) { $l = [Console]::In.ReadLine(); if ($l -eq $null) { break }; \
                 Write-Output \"got:$l\" }"
                    .into(),
            ],
        )
    } else {
        (
            "/bin/sh",
            vec![
                "-c".into(),
                "stty -echo; while IFS= read -r line; do echo \"got:$line\"; done".into(),
            ],
        )
    };
    LaunchPlan {
        program: program.into(),
        args,
        cwd: None,
        env: vec![],
        clear_env: false,
        size: pty_host::TermSize { cols: 80, rows: 24 },
        labels: [(
            yardsort_core::launch::WORKSPACE_LABEL.to_owned(),
            workspace.to_owned(),
        )]
        .into(),
        prompt: None,
    }
}

/// The entitlements service the environment names, or none.
fn entitlements() -> Result<yardsort_server::entitlements::Entitlements, String> {
    use yardsort_server::entitlements::Entitlements;
    let Ok(url) = std::env::var("YARDSORT_ENTITLEMENTS_URL") else {
        return Ok(Entitlements::none());
    };
    let url = url::Url::parse(&url).map_err(|e| format!("YARDSORT_ENTITLEMENTS_URL: {e}"))?;
    let token = std::env::var("YARDSORT_ENTITLEMENTS_TOKEN")
        .ok()
        .map(remote_proto::account::Secret::new);
    let http = yardsort_server::oidc::http_client_builder()
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?;
    Ok(Entitlements::service(url, token, http))
}
