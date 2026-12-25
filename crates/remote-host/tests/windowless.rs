//! A host with no window, against a real terminal daemon, on every system: it settles what an
//! earlier process left, serves terminals, records an exit as it happens, and lets go of the
//! profile so that the next holder finds the same terminals still running.
//!
//! It has a `main` of its own, because the daemon is this same executable run again with a flag,
//! as it is for every program that has one.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pty_host::{SessionInfo, SessionState};
use remote_host::account::Home;
use remote_host::windowless::{Place, Windowless};
use yardsort_core::forge::PullRequest;
use yardsort_core::remote::host::{CredentialStore, FileCredentials};
use yardsort_core::smoke;
use yardsort_core::store::{NewSession, RemoteHostRow, Store, WorkspaceRow};
use yardsort_core::workflow::{runs, waits};

const HOST: &str = "7f3c1a2b-0d4e-4f5a-8b6c-1d2e3f4a5b6c";
const DEVICE: &str = "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d";
const SOON: Duration = Duration::from_secs(15);

fn main() {
    yardsort_core::env::print_env_and_exit_if_asked();
    yardsort_core::daemon::run_daemon_and_exit_if_asked();
    yardsort_core::activity::hook::run_hook_and_exit_if_asked();
    smoke::run_and_exit_if_asked();

    // Short, for the sockets in it: a socket's path has little room.
    let mut folder = tempfile::Builder::new();
    folder.prefix("ysw");
    let dir = if cfg!(unix) {
        folder.tempdir_in("/tmp").or_else(|_| folder.tempdir())
    } else {
        folder.tempdir()
    }
    .unwrap();
    alone_in(dir.path());
    // Whatever fails, the daemon and what runs in it must not outlive the test.
    let _daemon = StopsDaemon(dir.path().join("data"));

    the_terminals_outlive_each_holder_and_an_exit_is_recorded(dir.path());
    println!("test the_terminals_outlive_each_holder_and_an_exit_is_recorded ... ok");
    without_a_daemon_it_does_not_start(dir.path());
    println!("test without_a_daemon_it_does_not_start ... ok");
    while_it_drives_a_device_approves_and_lets_a_test_run(dir.path());
    println!("test while_it_drives_a_device_approves_and_lets_a_test_run ... ok");
}

/// Nothing of the computer or the session this test runs in: its own profile, home and runtime
/// folder, and a plain login shell. Before any thread is started.
fn alone_in(dir: &Path) {
    for name in ["data", "home", "run"] {
        std::fs::create_dir(dir.join(name)).unwrap();
    }
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("YARDSORT_") {
            std::env::remove_var(name);
        }
    }
    std::env::set_var("YARDSORT_DATA_DIR", dir.join("data"));
    #[cfg(unix)]
    {
        std::env::set_var("HOME", dir.join("home"));
        std::env::set_var("XDG_RUNTIME_DIR", dir.join("run"));
        std::env::set_var("SHELL", "/bin/sh");
    }
}

struct StopsDaemon(std::path::PathBuf);

impl Drop for StopsDaemon {
    fn drop(&mut self) {
        if let Some(daemon) = yardsort_core::daemon::connect_existing(&self.0, Arc::new(|_| {})) {
            let _ = daemon.shutdown(true);
        }
    }
}

fn place(dir: &Path) -> Place {
    let credentials = dir.join("credentials");
    Place {
        data_dir: dir.join("data"),
        settings: dir.join("data/settings.toml"),
        credentials: Box::new(move || {
            Ok(Box::new(FileCredentials::new(&credentials).unwrap()) as Box<dyn CredentialStore>)
        }),
    }
}

fn start(dir: &Path) -> Arc<Windowless> {
    Windowless::start(place(dir), &|said| {
        panic!("nothing should go wrong: {said}")
    })
    .unwrap()
}

fn soon(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + SOON;
    while !done() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The terminals running, as a device's channel sees them.
fn running(home: &Windowless) -> Vec<SessionInfo> {
    let mut found = None;
    home.serve(&mut |context| {
        found = Some(
            context
                .terminals
                .list()
                .into_iter()
                .filter(|s| matches!(s.state, SessionState::Running))
                .collect(),
        );
    });
    found.expect("a computer that is signed in answers its devices")
}

fn the_terminals_outlive_each_holder_and_an_exit_is_recorded(dir: &Path) {
    let root = dir.join("project");
    std::fs::create_dir(&root).unwrap();
    // As an app that crashed leaves it: signed in, and a conversation marked running that is not.
    let workspace = {
        let store = Store::open(&dir.join("data/yardsort.db")).unwrap();
        store
            .set_remote_host(&RemoteHostRow {
                server_url: "https://remote.test".into(),
                server_id: "srv".into(),
                host_id: HOST.into(),
                device_id: DEVICE.into(),
                name: "Workstation".into(),
                enabled_at: 1,
                email: None,
            })
            .unwrap();
        store
            .add_project("project", &root.to_string_lossy())
            .unwrap();
        let workspace = store.workspaces().unwrap().remove(0).id;
        store
            .add_session(&NewSession {
                id: "left-running",
                workspace_id: &workspace,
                harness_id: "claude",
                title: "Left running",
                pty_session_id: "died-with-the-app",
                ..NewSession::default()
            })
            .unwrap();
        workspace
    };

    let first = start(dir);
    let left = first.store.session("left-running").unwrap().unwrap();
    assert!(!left.running, "its process is gone, and the records say so");
    assert!(running(&first).is_empty());

    // A device starts a shell. Nothing is carried out here yet, so none of that is offered.
    let mut started = None;
    first.serve(&mut |context| {
        assert!(context.workflow.is_none() && context.tests.is_none());
        let starting = context.starting.as_ref().expect("a device can start here");
        started = Some(starting.shell(&workspace).unwrap());
    });
    let shell = started.expect("served").id;

    // Let go, as for a window that opens: the store is closed, and the terminal runs on.
    let gone = Arc::downgrade(&first);
    drop(first);
    soon("the first holder to let go of the profile", || {
        gone.strong_count() == 0
    });
    let second = start(dir);
    let found = running(&second);
    let ids: Vec<_> = found.iter().map(|s| &s.id).collect();
    assert!(
        ids == [&shell],
        "the next holder finds it running, and only it: {ids:?}"
    );

    // An exit reaches the records of whoever holds the profile then.
    let run = || second.store.run_by_pty(&shell.0).unwrap().unwrap();
    assert_eq!(run().ended_at, None);
    let terminals = second.terminals.as_ref().unwrap();
    terminals.host.kill(&shell).unwrap();
    soon("the exit to be recorded", || run().ended_at.is_some());
}

/// Terminals in this process would die with it, and there is no window to say that they had.
fn without_a_daemon_it_does_not_start(dir: &Path) {
    std::env::set_var("YARDSORT_NO_DAEMON", "1");
    let refused = Windowless::start(place(dir), &|_| {});
    std::env::remove_var("YARDSORT_NO_DAEMON");
    let why = refused.err().expect("no daemon, no host");
    assert!(why.contains("No terminal daemon"), "{why}");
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

/// With no window anywhere: a device is lent the code and the say, and what it decides happens.
fn while_it_drives_a_device_approves_and_lets_a_test_run(dir: &Path) {
    let worktree = dir.join("project");
    let program = serde_json::to_string(&std::env::current_exe().unwrap()).unwrap();
    std::fs::create_dir_all(smoke::dir(&worktree)).unwrap();
    std::fs::write(
        smoke::dir(&worktree).join("probe.yaml"),
        // The environment probe: a program of this test's own that ends by itself.
        format!(
            "id: probe\nname: Probe\nversion: 1\nsteps:\n  - id: probe\n    action: run\n    \
             program: {program}\n    args: [\"--yardsort-print-env\"]\n"
        ),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("data/workflows")).unwrap();
    std::fs::write(dir.join("data/workflows/release.yaml"), RELEASE).unwrap();

    let host = start(dir);
    let shown = Arc::new(std::sync::Mutex::new(Vec::new()));
    let driving = host.drive({
        let shown = Arc::clone(&shown);
        Arc::new(move |title, _| {
            shown.lock().unwrap().push(title.to_owned());
            Ok(())
        })
    });
    let workspace = host.store.workspaces().unwrap().remove(0).id;
    let inputs = std::collections::BTreeMap::new();
    let request = runs::Request {
        workflow_id: "release",
        workspace_id: &workspace,
        inputs: &inputs,
        requested_by: "cli",
        unattended: false,
        origin_record: None,
        depth: 0,
        event: None,
        tracked: None,
    };
    let run = runs::queue(&host.store, &dir.join("data"), &request, &NoAgents).unwrap();
    let mut lent = None;
    soon("a device to be lent the code", || {
        host.serve(&mut |context| {
            let gate = context.workflow.as_ref().expect("workflows are answered");
            lent = gate.challenge(&host.store, &run, "sign-off").unwrap();
        });
        lent.is_some()
    });
    let code = lent.unwrap();
    host.serve(&mut |context| {
        let gate = context.workflow.as_ref().expect("workflows are answered");
        waits::decide_with_code(
            &host.store,
            &run,
            "sign-off",
            "approved",
            None,
            "phone",
            &code,
        )
        .unwrap();
        gate.wake();
    });
    soon("the run to end", || {
        host.store.workflow_run(&run).unwrap().unwrap().status == "succeeded"
    });
    let titles = shown.lock().unwrap().clone();
    let said = |title: &str| titles.iter().filter(|t| *t == title).count();
    assert_eq!(
        (said("before the yes"), said("after the yes")),
        (1, 1),
        "{titles:?}"
    );

    let request = smoke::runs::Request {
        test_id: "probe",
        workspace_id: &workspace,
        inputs: &inputs,
        requested_by: "cli",
        session_record_id: None,
        unattended: false,
    };
    let test = smoke::runs::queue(&host.store, &request).unwrap();
    assert!(test.awaiting_approval, "nobody has seen it");
    host.serve(&mut |context| {
        assert!(host.store.approve_test_run(&test.id).unwrap());
        context
            .tests
            .as_ref()
            .expect("tests are answered")
            .decided();
    });
    let ended = || host.store.test_run(&test.id).unwrap().unwrap();
    soon("the test to end", || ended().ended());
    assert_eq!(ended().status, "passed", "{:?}", ended().error);

    // Stopped, it offers none of it, and lets go of the profile whole.
    driving.stop();
    drop(driving);
    host.serve(&mut |context| assert!(context.workflow.is_none() && context.tests.is_none()));
    let gone = Arc::downgrade(&host);
    drop(host);
    soon("it to let go of the profile", || gone.strong_count() == 0);
}
