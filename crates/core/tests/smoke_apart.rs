//! A smoke test's run in a process of its own, with real ones: the program that started it is killed
//! and it goes on; its own process is killed and the next look ends it.
//!
//! It has a `main` of its own, because the program that has the profile, the run's process and the
//! programs its steps start are all this same executable run again with a flag.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use yardsort_core::env::{EnvSource, ShellEnv};
use yardsort_core::smoke;
use yardsort_core::smoke::progress::{Notice, Progress};
use yardsort_core::smoke::runner::{Driver, INTERRUPTED};
use yardsort_core::smoke::runs::{queue, Request};
use yardsort_core::store::{Store, TestRunRow};

/// Has the profile, as the app does: `--window <data directory>`.
const WINDOW: &str = "--window";
/// A step's program: says who started it in `<file>.seen`, and ends once `<file>.go` is there.
const HOLD: &str = "--hold";
/// In the environment the window launches programs in, and nowhere else.
const MARK: &str = "SMOKE_APART_MARK";
const SOON: Duration = Duration::from_secs(30);

fn main() {
    smoke::run_and_exit_if_asked();
    let mut args = std::env::args_os().skip(1);
    match args.next() {
        Some(flag) if flag == WINDOW => window(Path::new(&args.next().unwrap())),
        Some(flag) if flag == HOLD => hold(Path::new(&args.next().unwrap())),
        _ => {}
    }

    macro_rules! run {
        ($($test:ident),+ $(,)?) => {$(
            let started = Instant::now();
            $test(&Profile::new());
            println!("test {} ... ok ({:.1?})", stringify!($test), started.elapsed());
        )+};
    }
    run![
        a_run_goes_on_when_the_window_that_started_it_is_killed,
        a_run_whose_own_process_is_killed_is_ended_and_its_server_stopped,
        another_version_of_the_program_leaves_the_run_alone,
    ];
}

fn window(data_dir: &Path) -> ! {
    let store = Store::open(&data_dir.join("yardsort.db")).unwrap();
    let driver = Driver::new();
    loop {
        driver.tick(&store, data_dir, &launch_env()).unwrap();
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn hold(file: &Path) -> ! {
    #[cfg(unix)]
    let parent = std::os::unix::process::parent_id();
    #[cfg(not(unix))]
    let parent = 0;
    let mark = std::env::var(MARK).unwrap_or_default();
    // Moved into place whole: whoever waits for it reads it at once.
    let part = file.with_extension("part");
    std::fs::write(&part, format!("{} {parent} {mark}", std::process::id())).unwrap();
    std::fs::rename(&part, file.with_extension("seen")).unwrap();
    println!("holding");
    let started = Instant::now();
    while !file.with_extension("go").exists() {
        if started.elapsed() > SOON * 2 {
            std::process::exit(1);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    std::process::exit(0);
}

fn launch_env() -> Arc<ShellEnv> {
    let mut vars: BTreeMap<String, String> = std::env::vars().collect();
    vars.insert(MARK.into(), "from-the-login-shell".into());
    Arc::new(ShellEnv {
        vars,
        source: EnvSource::Process,
        warning: None,
    })
}

fn until<T>(what: &str, mut found: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(found) = found() {
            return found;
        }
        assert!(started.elapsed() < SOON, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A program of this test's, ended with it.
struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Who a holding step said it was: its own process, its parent's, and the mark it was given.
struct Held {
    #[cfg_attr(not(unix), allow(dead_code))]
    pid: u32,
    #[cfg_attr(not(unix), allow(dead_code))]
    parent: u32,
    mark: String,
}

struct Profile {
    dir: tempfile::TempDir,
    store: Store,
    workspace: String,
}

impl Profile {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let worktree = dir.path().join("wt");
        std::fs::create_dir_all(smoke::dir(&worktree)).unwrap();
        std::fs::create_dir_all(dir.path().join("data")).unwrap();
        let store = Store::open(&dir.path().join("data/yardsort.db")).unwrap();
        let project = store
            .add_project("app", &dir.path().join("code").to_string_lossy())
            .unwrap();
        let workspace = store
            .add_worktree(&project.id, "fix", &worktree.to_string_lossy(), None, None)
            .unwrap()
            .id;
        Self {
            dir,
            store,
            workspace,
        }
    }

    fn data_dir(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Queue an approved run of a server that stays up and a step that waits to be let go.
    fn queue(&self) -> String {
        let quoted = |path: &Path| serde_json::to_string(&path.to_string_lossy()).unwrap();
        let program = quoted(&std::env::current_exe().unwrap());
        let step = |id: &str, action: &str| {
            format!(
                "  - id: {id}\n    action: {action}\n    program: {program}\n    args: [\"{HOLD}\", {}]\n",
                quoted(&self.file(id))
            )
        };
        let yaml = format!(
            "id: held\nname: Held\nversion: 1\nsetup:\n{}steps:\n{}",
            step("server", "start"),
            step("work", "run")
        );
        let worktree = self.dir.path().join("wt");
        std::fs::write(smoke::dir(&worktree).join("held.yaml"), yaml).unwrap();
        let request = Request {
            test_id: "held",
            workspace_id: &self.workspace,
            inputs: &BTreeMap::new(),
            requested_by: "app",
            session_record_id: None,
            unattended: false,
        };
        let id = queue(&self.store, &request).unwrap().id;
        assert!(self.store.approve_test_run(&id).unwrap());
        id
    }

    fn run(&self, id: &str) -> TestRunRow {
        self.store.test_run(id).unwrap().unwrap()
    }

    fn ended(&self, id: &str) -> Option<TestRunRow> {
        Some(self.run(id)).filter(|run| run.ended())
    }

    /// Wait for a holding step to say who it is.
    fn held(&self, step: &str) -> Held {
        let said = self.file(step).with_extension("seen");
        let text = until(step, || std::fs::read_to_string(&said).ok());
        let mut words = text.split(' ');
        Held {
            pid: words.next().unwrap().parse().unwrap(),
            parent: words.next().unwrap().parse().unwrap(),
            mark: words.next().unwrap_or_default().to_owned(),
        }
    }

    fn let_go(&self, step: &str) {
        std::fs::write(self.file(step).with_extension("go"), "").unwrap();
    }
}

fn a_run_goes_on_when_the_window_that_started_it_is_killed(profile: &Profile) {
    let id = profile.queue();
    let window = Program(
        Command::new(std::env::current_exe().unwrap())
            .arg(WINDOW)
            .arg(profile.data_dir())
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let work = profile.held("work");
    assert_eq!(
        work.mark, "from-the-login-shell",
        "its programs have the environment the window launches in"
    );
    #[cfg(unix)]
    assert_ne!(work.parent, window.0.id(), "the run is not the window's");
    drop(window);

    // The next to have the profile finds it under way, and leaves it so.
    let next = Driver::new();
    let progress = Progress::default();
    for _ in 0..5 {
        next.tick(&profile.store, &profile.data_dir(), &launch_env())
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(profile.run(&id).status, "running");
    let seen = progress.look(&profile.store).unwrap();
    assert!(seen.contains(&Notice::Runs), "{seen:?}");
    assert!(
        seen.contains(&Notice::Output {
            run_id: id.clone(),
            step_id: "work".into()
        }),
        "its output is followed by a window that did not start it: {seen:?}"
    );
    assert_eq!(progress.look(&profile.store).unwrap(), Vec::new());

    profile.let_go("work");
    let run = until("the run", || profile.ended(&id));
    assert_eq!(run.status, "passed", "{:?}", run.error);
    assert!(
        next.tick(&profile.store, &profile.data_dir(), &launch_env())
            .unwrap(),
        "the next is told that it ended"
    );
    assert_eq!(progress.look(&profile.store).unwrap(), vec![Notice::Runs]);
}

#[cfg(not(unix))]
fn a_run_whose_own_process_is_killed_is_ended_and_its_server_stopped(_: &Profile) {
    // There the run's servers are in a job that the system ends with its process (`process.rs`).
}

#[cfg(unix)]
fn a_run_whose_own_process_is_killed_is_ended_and_its_server_stopped(profile: &Profile) {
    let alive = |pid: u32| {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    let id = profile.queue();
    let driver = Driver::new();
    let tick = || {
        driver
            .tick(&profile.store, &profile.data_dir(), &launch_env())
            .unwrap()
    };
    assert!(tick());
    let server = profile.held("server");
    let work = profile.held("work");
    assert_eq!(server.parent, work.parent, "one process has the whole run");
    assert_ne!(server.parent, std::process::id(), "and it is not this one");
    assert!(!tick(), "nothing has changed while it goes on");
    let killed = Command::new("kill")
        .args(["-9", &work.parent.to_string()])
        .status()
        .unwrap();
    assert!(killed.success());

    let run = until("the run to be ended", || {
        tick();
        profile.ended(&id)
    });
    assert_eq!(run.status, "errored");
    assert_eq!(run.error.as_deref(), Some(INTERRUPTED));
    until("its server to be stopped", || {
        (!alive(server.pid)).then_some(())
    });
    // A step's own process is not looked for: it is ended by hand.
    let _ = Command::new("kill").arg(work.pid.to_string()).status();
}

fn another_version_of_the_program_leaves_the_run_alone(profile: &Profile) {
    let id = profile.queue();
    let status = Command::new(std::env::current_exe().unwrap())
        .arg("--yardsort-test-run")
        .arg(profile.data_dir())
        .arg(&id)
        .arg("0.0.1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1));
    assert_eq!(profile.run(&id).status, "queued");
}
