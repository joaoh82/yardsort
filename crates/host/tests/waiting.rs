//! `yardsort-host waiting`, with the real program at both ends: `serve` carries a profile's work
//! out, and a person at a terminal answers what waits for them. A script and an agent's terminal
//! are refused, whatever they type.
#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use yardsort_core::forge::PullRequest;
use yardsort_core::presence;
use yardsort_core::smoke;
use yardsort_core::store::{Store, WorkspaceRow};
use yardsort_core::workflow::{runs, waits};

const SOON: Duration = Duration::from_secs(60);

const RELEASE: &str = "id: release
name: Release
version: 1
trigger:
  kind: manual
steps:
  - id: sign-off
    action: approve
    prompt: Ship it?
";

const CHECK: &str = "id: check
name: Check
version: 1
steps:
  - id: write
    action: run
    program: touch
    args: [carried-out]
  - id: look
    action: manual
    prompt: Is it there?
";

struct NoAgents;

impl runs::Look for NoAgents {
    fn harness(&self, _: &str) -> Result<String, String> {
        Err("No agents here.".into())
    }

    fn pull_request(&self, _: &WorkspaceRow) -> Result<Option<PullRequest>, String> {
        Ok(None)
    }
}

/// A profile, a home and a runtime folder of their own, and the host running on them.
struct Host {
    dir: tempfile::TempDir,
    serve: Option<Child>,
}

impl Host {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("ysa")
            .tempdir_in("/tmp")
            .or_else(|_| tempfile::tempdir())
            .unwrap();
        for folder in ["data/workflows", "home", "run", "project/.yardsort/tests"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        let write = |path: &str, text| std::fs::write(dir.path().join(path), text).unwrap();
        write("data/settings.toml", "[dashboard]\nenabled = false\n");
        write("data/workflows/release.yaml", RELEASE);
        write("project/.yardsort/tests/check.yaml", CHECK);
        Self { dir, serve: None }
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_yardsort-host"));
        command
            .env_clear()
            .env("HOME", self.dir.path().join("home"))
            .env("PATH", "/usr/bin:/bin")
            .env("SHELL", "/bin/sh")
            .env("YARDSORT_DATA_DIR", self.data())
            .env("XDG_RUNTIME_DIR", self.dir.path().join("run"))
            .stdin(Stdio::null());
        command
    }

    fn serve(&mut self) {
        let log = std::fs::File::create(self.dir.path().join("serve.log")).unwrap();
        let child = self
            .command()
            .arg("serve")
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        self.serve = Some(child);
        until("serve to answer", || {
            self.status().contains("Host: running")
        });
    }

    fn status(&self) -> String {
        let said = self.command().arg("status").output().unwrap().stdout;
        String::from_utf8_lossy(&said).into_owned()
    }

    /// `waiting` at a terminal of its own, with `typed` answering each question that ends so.
    fn waiting(&self, env: &[(&str, &str)], typed: &[(&str, &str)]) -> (bool, String) {
        let (mut ours, theirs) = terminal();
        let mut child = self
            .command()
            .arg("waiting")
            .envs(env.iter().copied())
            .stdin(theirs.try_clone().unwrap())
            .stdout(theirs.try_clone().unwrap())
            .stderr(theirs)
            .spawn()
            .unwrap();
        let mut reading = ours.try_clone().unwrap();
        let (say, said) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut some = [0; 4096];
            // It ends with an error once nothing has the terminal any more.
            while let Ok(n @ 1..) = reading.read(&mut some) {
                let _ = say.send(some[..n].to_vec());
            }
        });
        let mut all = Vec::new();
        let mut answers = typed.iter().peekable();
        let mut from = 0;
        let since = Instant::now();
        loop {
            match said.recv_timeout(Duration::from_millis(100)) {
                Ok(more) => all.extend(more),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) => {}
            }
            let text = String::from_utf8_lossy(&all[from..]).into_owned();
            if let Some((question, answer)) = answers.peek() {
                if text.trim_end().ends_with(question) {
                    from = all.len();
                    ours.write_all(format!("{answer}\n").as_bytes()).unwrap();
                    answers.next();
                }
            }
            if child.try_wait().unwrap().is_some() && since.elapsed() > SOON {
                break;
            }
            assert!(
                since.elapsed() < SOON,
                "it still waits: {}",
                String::from_utf8_lossy(&all)
            );
        }
        let ok = child.wait().unwrap().success();
        (ok, String::from_utf8_lossy(&all).replace('\r', ""))
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let log = std::fs::read_to_string(self.dir.path().join("serve.log"));
            eprintln!("--- serve\n{}", log.unwrap_or_default());
        }
        if let Some(mut serve) = self.serve.take() {
            let _ = serve.kill();
            let _ = serve.wait();
        }
        let quiet = std::sync::Arc::new(|_| {});
        if let Some(daemon) = yardsort_core::daemon::connect_existing(&self.data(), quiet) {
            let _ = daemon.shutdown(true);
        }
    }
}

/// A terminal: the side that types, and the side a program has.
fn terminal() -> (std::fs::File, OwnedFd) {
    let (mut ours, mut theirs) = (0, 0);
    // SAFETY: both are valid for writing, and the rest may be null.
    let made = unsafe {
        libc::openpty(
            &mut ours,
            &mut theirs,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: both were just opened, and nothing else owns them. Kept from the programs this
    // starts, or the terminal would outlive the one that is asked.
    unsafe {
        for fd in [ours, theirs] {
            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
        (
            std::fs::File::from_raw_fd(ours),
            OwnedFd::from_raw_fd(theirs),
        )
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let since = Instant::now();
    while !done() {
        assert!(since.elapsed() < SOON, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn queue(store: &Store, data: &Path, workspace: &str) -> (String, String) {
    let inputs = std::collections::BTreeMap::new();
    let release = runs::Request {
        workflow_id: "release",
        workspace_id: workspace,
        inputs: &inputs,
        requested_by: "cli",
        unattended: false,
        origin_record: None,
        depth: 0,
        event: None,
        tracked: None,
    };
    let check = smoke::runs::Request {
        test_id: "check",
        workspace_id: workspace,
        inputs: &inputs,
        requested_by: "cli",
        session_record_id: None,
        unattended: false,
    };
    (
        runs::queue(store, data, &release, &NoAgents).unwrap(),
        smoke::runs::queue(store, &check).unwrap().id,
    )
}

#[test]
fn a_person_answers_what_waits_and_nobody_else_does() {
    let mut host = Host::new();
    let project = host.dir.path().join("project");
    let store = Store::open(&host.data().join("yardsort.db")).unwrap();
    store
        .add_project("project", &project.to_string_lossy())
        .unwrap();
    let workspace = store.workspaces().unwrap().remove(0).id;

    host.serve();
    assert!(presence::carried_out(&host.data()), "`ys` may queue here");
    let (ok, said) = host.waiting(&[], &[]);
    assert!(ok && said.contains("Nothing waits for you."), "{said}");
    let (release, check) = queue(&store, &host.data(), &workspace);
    until("the workflow to wait", || {
        !waits::list_open(&store).unwrap().is_empty()
    });
    let status = host.status();
    assert!(status.contains("Waiting for you: 2"), "{status}");

    let script = host.command().arg("waiting").output().unwrap();
    assert!(!script.status.success());
    let why = String::from_utf8_lossy(&script.stderr).into_owned();
    assert!(why.contains("needs a person at a terminal"), "{why}");
    let (ok, said) = host.waiting(&[("YARDSORT_RUN_ID", "1")], &[]);
    assert!(!ok && said.contains("never an agent"), "{said}");
    assert!(!said.contains("Ship it?"), "nor is it shown: {said}");
    assert_eq!(
        store.test_run(&check).unwrap().unwrap().status,
        "awaiting_approval"
    );

    // The test first: seen whole, and run. Then the workflow, left once and then approved.
    let (ok, said) = host.waiting(
        &[],
        &[
            ("[l]eave it?", "s"),
            ("[l]eave it?", "r"),
            ("[l]eave it?", "l"),
        ],
    );
    assert!(ok, "{said}");
    for part in [
        "touch",
        "carried-out",
        "id: check",
        "It runs now",
        "Ship it?",
        "Left waiting.",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    until("the test to ask for a look", || {
        let steps = store.test_steps(&check).unwrap();
        steps.iter().any(|step| step.status == "waiting")
    });
    assert!(project.join("carried-out").exists());
    let (ok, said) = host.waiting(
        &[],
        &[
            ("[l]eave it?", "p"),
            ("What you saw (may be empty):", "a file"),
            ("[l]eave it?", "a"),
        ],
    );
    assert!(ok && said.contains("Is it there?"), "{said}");
    until("both to end", || {
        let run = store.workflow_run(&release).unwrap().unwrap();
        store.test_run(&check).unwrap().unwrap().status == "passed" && run.status == "succeeded"
    });
    let (_, said) = host.waiting(&[], &[]);
    assert!(said.contains("Nothing waits for you."), "{said}");

    // Asked to stop, it does so soon, and says that nobody carries work out any more.
    let mut serve = host.serve.take().unwrap();
    // SAFETY: a signal to a child of ours that has not been waited for.
    unsafe { libc::kill(serve.id() as i32, libc::SIGTERM) };
    let since = Instant::now();
    assert!(serve.wait().unwrap().success());
    assert!(since.elapsed() < Duration::from_secs(10));
    assert!(!presence::carried_out(&host.data()));
}
