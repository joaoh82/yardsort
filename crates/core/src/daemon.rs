//! Starting, finding and talking to `yardsortd`.
//!
//! The daemon is **this same executable**, re-run with a flag — the trick `--yardsort-print-env`
//! already uses in [`crate::env`]. No second binary means nothing extra to bundle, sign or
//! notarize on three platforms, and the daemon can never be a different build from the app that
//! started it.
//!
//! One daemon per data directory, so `YARDSORT_DATA_DIR` isolates a throwaway profile's agents
//! the way it isolates its database.

use std::fs::OpenOptions;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pty_host::{EventSink, PtyHost, TerminalHost};
use pty_ipc::{DaemonClient, Endpoint, ServeOptions, IDLE_GRACE};
use serde::Serialize;
use specta::Type;

use crate::settings::TerminalSettings;

/// Makes this executable *be* the daemon. See [`run_daemon_and_exit_if_asked`].
const DAEMON_FLAG: &str = "--yardsort-daemon";

/// How long to wait for a daemon we have just spawned to start listening.
const START_TIMEOUT: Duration = Duration::from_secs(10);
const START_POLL: Duration = Duration::from_millis(25);

/// Run as the daemon and never return, when asked to. Called before anything Tauri does, so a
/// daemon never creates a window, a webview or a tray icon — it is a plain background process.
///
/// `yardsort --yardsort-daemon <socket> [<exit spool directory>]`. Its output is wherever
/// whoever started it pointed it: `daemon.log` when the app did, the terminal when you did.
/// Without a spool directory it keeps no exits for absent clients, as daemons before the spool
/// existed did not.
pub fn run_daemon_and_exit_if_asked() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(DAEMON_FLAG)) {
        return;
    }
    let Some(socket) = args.next() else {
        eprintln!("{DAEMON_FLAG} needs a socket to listen on");
        std::process::exit(2);
    };
    let options = ServeOptions {
        spool_dir: args.next().map(std::path::PathBuf::from),
    };
    let result = pty_ipc::serve_with(
        &Endpoint::parse(&socket),
        env!("CARGO_PKG_VERSION"),
        IDLE_GRACE,
        options,
    );
    if let Err(error) = result {
        eprintln!("the terminal daemon stopped: {error}");
        std::process::exit(1);
    }
    std::process::exit(0);
}

/// What the app ended up talking to, as the status bar and a bug report want it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DaemonStatus {
    /// False when terminals are running inside the app instead — `YARDSORT_NO_DAEMON`, or a
    /// daemon that could not be reached. They then die with the app, as they did before.
    pub running: bool,
    pub version: Option<String>,
    pub pid: Option<u32>,
    /// Where the daemon listens, and where it writes when something goes wrong.
    pub endpoint: String,
    pub log_path: String,
    /// Why there is no daemon, when there should have been one.
    pub problem: Option<String>,
    /// Set when a daemon is running that this build cannot talk to — the app was updated
    /// underneath agents that are still working. It says how many, so they can be asked about
    /// rather than stopped behind the user's back.
    pub stranded_sessions: Option<u32>,
}

/// What the app ended up talking to.
pub struct Connected {
    pub host: Arc<dyn TerminalHost>,
    /// The same object as `host` when there is a daemon, for the things only a daemon can do.
    pub client: Option<Arc<DaemonClient>>,
    pub status: DaemonStatus,
}

/// What became of [`share_out`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Share {
    Set,
    /// Their programs hold more memory than the ceiling now, and setting it would end some of them.
    /// Everything else was set.
    InUse,
    /// The terminals have no scope of their own: not Linux, no systemd, or a service somebody
    /// wrote. Nothing limits them.
    NoScope,
    /// systemd would not.
    Refused,
}

/// Set what the terminals of the daemon `pid` may use of this computer: less of the processor than
/// other applications while both want it, and no more memory together than `settings` allow.
pub fn share_out(pid: u32, settings: &TerminalSettings) -> Share {
    #[cfg(target_os = "linux")]
    return crate::own_scope::share_out(pid, settings);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (pid, settings);
        Share::NoScope
    }
}

/// This computer's memory in bytes, when [`share_out`] can limit how much of it the terminals of the
/// daemon `pid` use.
pub fn memory_to_share(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    return crate::own_scope::memory_to_share(pid);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

/// Find the daemon for `data_dir`, starting one if there is none, and connect to it. Its terminals
/// get their share of the computer from `terminals`, whoever started it.
///
/// `YARDSORT_NO_DAEMON` keeps the host in this process instead — for debugging, and so the tests
/// do not each need a second process.
pub fn connect(data_dir: &Path, terminals: &TerminalSettings, events: EventSink) -> Connected {
    let connected = connect_to_any(data_dir, events);
    if let Some(pid) = connected.status.pid {
        match share_out(pid, terminals) {
            Share::Set | Share::NoScope => {}
            Share::InUse => eprintln!(
                "the terminals use more memory than their limit now, so it is not set until \
                 Yardsort next starts"
            ),
            Share::Refused => eprintln!("systemd would not limit what the terminals use"),
        }
    }
    connected
}

fn connect_to_any(data_dir: &Path, events: EventSink) -> Connected {
    let endpoints = Endpoint::all_for_data_dir(data_dir);
    let endpoint = endpoints[0].clone();
    let log_path = data_dir.join("daemon.log");
    // Where a daemon started here keeps exits for a client that is gone; see `activity`.
    let spool_dir = crate::activity::spool_dir(data_dir);
    let in_process = |problem: Option<String>| Connected {
        host: Arc::new(PtyHost::new(Arc::clone(&events))),
        client: None,
        status: DaemonStatus {
            running: false,
            version: None,
            pid: None,
            endpoint: endpoint.to_string(),
            log_path: log_path.display().to_string(),
            problem,
            stranded_sessions: None,
        },
    };

    if crate::legacy::env_var_os("NO_DAEMON").is_some() {
        eprintln!("YARDSORT_NO_DAEMON is set: terminals run in this process and die with it");
        return in_process(None);
    }

    // Where it answered, which is not always where a new one would go.
    let (endpoint, client) = match connect_or_start(&endpoints, &log_path, &spool_dir, &events) {
        Ok((endpoint, client)) => (endpoint, Arc::new(client)),
        Err(error) => {
            // Falling back keeps the app usable: terminals work, they just will not outlive it.
            // The status bar says so, and `daemon.log` says why.
            eprintln!("could not reach a terminal daemon ({error}); running one in-process");
            return in_process(Some(error.to_string()));
        }
    };

    let info = client.daemon_info().clone();
    let verdict = verdict(info.protocol, info.running_sessions);
    if verdict != Verdict::Use {
        // An update landed under a daemon started by the previous version.
        eprintln!(
            "the running daemon speaks protocol {} and this build speaks {}",
            info.protocol,
            pty_ipc::PROTOCOL
        );
    }
    match verdict {
        Verdict::Use => {}
        Verdict::KeepOlder => {
            // Everything its agents need, it still does. Only sharing their terminals beyond
            // this computer waits for it to be replaced, which happens once it is idle.
            eprintln!(
                "keeping it for its {} running session(s); sharing terminals waits until it is \
                 replaced",
                info.running_sessions
            );
        }
        Verdict::Strand => {
            // Leave it alone, say so, and run terminals in-process until those agents are done
            // and the app is restarted.
            let mut fallback = in_process(Some(format!(
                "{} agent(s) are still running under Yardsort {}, which this version cannot \
                 talk to. Finish or stop them, then restart Yardsort",
                info.running_sessions, info.version
            )));
            fallback.status.stranded_sessions = Some(info.running_sessions);
            return fallback;
        }
        Verdict::Replace => {
            let _ = client.shutdown(false);
            drop(client);
            return match replace_daemon(&endpoint, &endpoints, &log_path, &spool_dir, &events) {
                Ok((endpoint, client)) => connected_to(client, endpoint, log_path),
                Err(error) => in_process(Some(error.to_string())),
            };
        }
    }
    connected_to(client, endpoint, log_path)
}

/// What to do with the daemon that answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// It is this build's own kind: use it.
    Use,
    /// Older, with agents running in it, but still understood: use it for local terminals, and
    /// leave numbered output and control leases until it is replaced.
    KeepOlder,
    /// Nothing is running in it: replace it with one of this build.
    Replace,
    /// It has agents in it and speaks a protocol this build does not know. Replacing it would
    /// kill work nobody agreed to lose, and using it would fail in ways nothing can predict.
    Strand,
}

fn verdict(protocol: u32, running_sessions: u32) -> Verdict {
    if protocol == pty_ipc::PROTOCOL {
        Verdict::Use
    } else if running_sessions == 0 {
        Verdict::Replace
    } else if (pty_ipc::OLDEST_PROTOCOL..pty_ipc::PROTOCOL).contains(&protocol) {
        Verdict::KeepOlder
    } else {
        Verdict::Strand
    }
}

/// Where this profile's daemon listens, as text. For diagnostics — `ys doctor` and bug reports.
pub fn endpoint_for(data_dir: &Path) -> String {
    Endpoint::for_data_dir(data_dir).to_string()
}

/// Attach to a daemon that is already running for `data_dir`, and never start one.
///
/// For clients that only want to report what is there — a listing that started a daemon would be
/// answering its own question, and would leave a process behind on a machine that had none.
pub fn connect_existing(data_dir: &Path, events: EventSink) -> Option<DaemonClient> {
    attach_any(&Endpoint::all_for_data_dir(data_dir), &events).map(|(_, client)| client)
}

fn connected_to(
    client: Arc<DaemonClient>,
    endpoint: Endpoint,
    log_path: std::path::PathBuf,
) -> Connected {
    let info = client.daemon_info().clone();
    Connected {
        host: Arc::clone(&client) as Arc<dyn TerminalHost>,
        client: Some(client),
        status: DaemonStatus {
            running: true,
            version: Some(info.version),
            pid: Some(info.pid),
            endpoint: endpoint.to_string(),
            log_path: log_path.display().to_string(),
            problem: None,
            stranded_sessions: None,
        },
    }
}

/// Start a daemon of *this* version once the older one at `old` has stood down, and connect to
/// it.
fn replace_daemon(
    old: &Endpoint,
    endpoints: &[Endpoint],
    log_path: &Path,
    spool_dir: &Path,
    events: &EventSink,
) -> std::io::Result<(Endpoint, Arc<DaemonClient>)> {
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        // The old daemon has to let go of the socket before a new one can take it.
        if attach(old, events).is_err() {
            break;
        }
        if Instant::now() >= deadline {
            return Err(std::io::Error::other(
                "the previous daemon would not stand down",
            ));
        }
        std::thread::sleep(START_POLL);
    }
    let (endpoint, client) = connect_or_start(endpoints, log_path, spool_dir, events)?;
    if client.speaks_our_protocol() {
        Ok((endpoint, Arc::new(client)))
    } else {
        Err(std::io::Error::other(
            "a daemon of the wrong version keeps taking the socket",
        ))
    }
}

/// Connect to a daemon listening at any of `endpoints`, or start one at the first and connect to
/// that. Says which answered.
fn connect_or_start(
    endpoints: &[Endpoint],
    log_path: &Path,
    spool_dir: &Path,
    events: &EventSink,
) -> std::io::Result<(Endpoint, DaemonClient)> {
    if let Some(found) = attach_any(endpoints, events) {
        return Ok(found);
    }
    // Nobody answered. Two copies of Yardsort starting at once would both get here, and must not
    // both start a daemon: only whoever holds the lock spawns, and the other waits for theirs.
    let ours = Lock::take(&log_path.with_extension("lock"));
    if let Some(found) = attach_any(endpoints, events) {
        return Ok(found);
    }
    let endpoint = &endpoints[0];
    if ours.is_some() {
        spawn_daemon(endpoint, log_path, spool_dir)?;
    }

    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        match attach(endpoint, events) {
            Ok(client) => return Ok((endpoint.clone(), client)),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => std::thread::sleep(START_POLL),
        }
    }
}

/// The first of `endpoints` a daemon answers at.
fn attach_any(endpoints: &[Endpoint], events: &EventSink) -> Option<(Endpoint, DaemonClient)> {
    endpoints.iter().find_map(|endpoint| {
        attach(endpoint, events)
            .ok()
            .map(|client| (endpoint.clone(), client))
    })
}

fn attach(endpoint: &Endpoint, events: &EventSink) -> std::io::Result<DaemonClient> {
    DaemonClient::connect(endpoint, "yardsort", Arc::clone(events))
}

/// Start this executable again, detached, as the daemon.
fn spawn_daemon(endpoint: &Endpoint, log_path: &Path, spool_dir: &Path) -> std::io::Result<()> {
    clear_stale(endpoint);
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command
        .arg(DAEMON_FLAG)
        .arg(endpoint.as_os_str())
        .arg(spool_dir.as_os_str());
    let started = spawn_detached(&mut command, log_path)?;
    // Before anybody can ask it for a terminal, so every terminal starts in there with it.
    #[cfg(target_os = "linux")]
    crate::own_scope::give(started.id());
    #[cfg(not(target_os = "linux"))]
    drop(started);
    Ok(())
}

/// Start `command` as a process that outlives this one, with what it says in a log of its own.
pub fn spawn_detached(
    command: &mut std::process::Command,
    log_path: &Path,
) -> std::io::Result<std::process::Child> {
    spawn_apart(command.stdin(std::process::Stdio::null()), log_path)
}

/// [`spawn_detached`], with whatever the caller gives it to read.
pub(crate) fn spawn_apart(
    command: &mut std::process::Command,
    log_path: &Path,
) -> std::io::Result<std::process::Child> {
    // A process with no terminal has nowhere to complain to, so it is given a log. Handing the
    // child the file is simpler than having it reopen its own output, and works the same on
    // every platform. A daemon started by hand keeps the terminal it was started from.
    match log_file(log_path) {
        Some((out, err)) => {
            command.stdout(out).stderr(err);
        }
        None => {
            command
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
        }
    }
    // The process that starts a daemon may be the Floor Manager's `ys`. On Windows a terminal
    // keeps the daemon's environment, so the marker would gate every later agent, and the
    // settings directory would follow them too. Neither is a variable a child should carry.
    scrub_coordinator_env(command);
    detach(command);
    let started = command.spawn();
    #[cfg(windows)]
    if started
        .as_ref()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied)
    {
        stay_in_the_job(command);
        return command.spawn();
    }
    started
}

/// A socket file left behind by a daemon that was killed cannot be connected to, and would stop
/// its replacement binding. Only ever called having already failed to connect, so it is a corpse.
fn clear_stale(endpoint: &Endpoint) {
    if let Endpoint::Path(path) = endpoint {
        let _ = std::fs::remove_file(path);
    }
}

/// Each daemon starts its log afresh: the interesting run is the current one, and nothing here
/// should grow without bound in somebody's data directory.
fn log_file(path: &Path) -> Option<(std::process::Stdio, std::process::Stdio)> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .ok()?;
    let second = file.try_clone().ok()?;
    Some((file.into(), second.into()))
}

/// Drop the Floor Manager's marker, its test wait, and the settings directory from a process
/// that will outlive this one.
///
/// On Windows a terminal inherits the daemon's environment instead of replacing it, so a name
/// left here is a name every later agent sees. [`crate::env`] strips the same names from the
/// environment handed to a program directly.
fn scrub_coordinator_env(command: &mut std::process::Command) {
    command
        .env_remove(crate::coordinator::ENV)
        .env_remove(crate::coordinator::CONFIRM_WAIT_ENV)
        .env_remove(crate::paths::CONFIG_DIR_ENV[0])
        .env_remove(crate::paths::CONFIG_DIR_ENV[1]);
}

/// Put a process outside this one's session and process group, so closing the terminal (or
/// the app) that started it does not take it down with a signal.
#[cfg(unix)]
fn detach(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // Safety: `setsid` is async-signal-safe, which is the rule for anything between fork and
    // exec. It only fails when we are already a group leader, which a child never is.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
}

/// No console window, its own process group, and out of any job that would otherwise kill it when
/// the app it was launched from exits.
#[cfg(windows)]
fn detach(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    command.creation_flags(APART | CREATE_BREAKAWAY_FROM_JOB);
}

/// [`detach`], for a job that lets nothing out of it: Windows then refuses to start the process at
/// all. In the job it still outlives this process, and goes when the job does. `cargo test` runs
/// everything in one like that.
#[cfg(windows)]
fn stay_in_the_job(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(APART);
}

/// `DETACHED_PROCESS` and `CREATE_NEW_PROCESS_GROUP`.
#[cfg(windows)]
const APART: u32 = 0x0000_0008 | 0x0000_0200;

/// A lock file held for as long as the guard lives, so that two copies of Yardsort starting at
/// the same moment do not start two daemons for the same profile.
///
/// [`take`](Lock::take) returns `None` when somebody else holds it. On Unix that never happens —
/// `flock` waits, and by the time it returns the other app has finished and there is a daemon to
/// connect to. On Windows the file is opened without sharing, so the second app is turned away
/// and waits for the first one's daemon instead.
struct Lock(
    /// The open file *is* the lock; the OS releases it when this closes, including if the
    /// process dies holding it.
    #[allow(dead_code)]
    std::fs::File,
);

impl Lock {
    fn take(path: &Path) -> Option<Self> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut options = OpenOptions::new();
        options.create(true).write(true).truncate(false);
        exclusive(&mut options);
        let file = options.open(path).ok()?;
        wait_for_it(&file);
        Some(Self(file))
    }
}

#[cfg(unix)]
fn exclusive(_options: &mut OpenOptions) {}

/// Opening with no sharing at all: a second app cannot open the file while this one holds it.
#[cfg(windows)]
fn exclusive(options: &mut OpenOptions) {
    use std::os::windows::fs::OpenOptionsExt;
    options.share_mode(0);
}

#[cfg(unix)]
fn wait_for_it(file: &std::fs::File) {
    use std::os::fd::AsRawFd;
    // Safety: an ordinary advisory lock on a descriptor we own. It blocks until the lock is
    // ours, and is released when the file closes — including if this process dies holding it.
    unsafe {
        libc::flock(file.as_raw_fd(), libc::LOCK_EX);
    }
}

#[cfg(not(unix))]
fn wait_for_it(_file: &std::fs::File) {
    // Opening the file exclusively was the lock.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_daemon_with_agents_is_kept_and_only_an_unknown_one_strands_them() {
        let ours = pty_ipc::PROTOCOL;
        assert_eq!(verdict(ours, 0), Verdict::Use);
        assert_eq!(verdict(ours, 3), Verdict::Use);
        // The version before numbered output and leases: idle, it makes way; busy, it stays.
        assert_eq!(verdict(1, 0), Verdict::Replace);
        assert_eq!(verdict(1, 3), Verdict::KeepOlder);
        // One from a newer build, or from nothing we know: its agents are not ours to touch.
        assert_eq!(verdict(ours + 1, 3), Verdict::Strand);
        assert_eq!(verdict(ours + 1, 0), Verdict::Replace);
        assert_eq!(verdict(0, 1), Verdict::Strand);
    }

    #[test]
    fn the_daemon_flag_is_the_first_argument_or_nothing_happens() {
        // Nothing to assert beyond "it returns": the real test is that the app still starts, and
        // every other test in this crate would fail if this exited the process.
        run_daemon_and_exit_if_asked();
    }

    /// A killed daemon leaves a socket file nobody can connect to; starting a new one has to
    /// clear it first, or the replacement cannot bind.
    #[cfg(unix)]
    #[test]
    fn a_stale_socket_is_cleared_out_of_the_way() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("daemon.sock");
        std::fs::write(&socket, b"corpse").unwrap();

        clear_stale(&Endpoint::Path(socket.clone()));
        assert!(!socket.exists());

        // Nothing to clear is not a failure, and a named pipe has no file to remove.
        clear_stale(&Endpoint::Path(socket));
        clear_stale(&Endpoint::Namespaced("yardsort-test.sock".into()));
    }

    /// Two copies of Yardsort starting at once must not start two daemons for one profile. The
    /// lock is what serialises them; the loser then finds the winner's daemon on its retry.
    #[test]
    fn only_one_app_at_a_time_gets_to_start_a_daemon() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daemon.lock");
        let inside = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));

        let racers: Vec<_> = (0..8)
            .map(|_| {
                let (path, inside, peak) = (path.clone(), Arc::clone(&inside), Arc::clone(&peak));
                std::thread::spawn(move || {
                    let Some(_held) = Lock::take(&path) else {
                        return;
                    };
                    let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(20));
                    inside.fetch_sub(1, Ordering::SeqCst);
                })
            })
            .collect();
        for racer in racers {
            racer.join().unwrap();
        }
        assert_eq!(peak.load(Ordering::SeqCst), 1, "two apps spawned at once");
    }

    /// A daemon an earlier release started at another of the profile's addresses is the one to
    /// use: starting a second would take its agents for ended.
    #[cfg(unix)]
    #[test]
    fn a_daemon_at_an_earlier_address_is_found_and_none_is_started() {
        let dir = tempfile::tempdir().unwrap();
        let endpoints = [
            Endpoint::Path(dir.path().join("run").join("now.sock")),
            Endpoint::Path(dir.path().join("daemon.sock")),
        ];
        let earlier = endpoints[1].clone();
        // It runs in the test process, and a daemon left idle for its grace exits the process it is
        // in, with status 0: every test still to run would be dropped, and the run still pass. So
        // the grace outlasts any run.
        const OUTLASTS_THE_TESTS: Duration = Duration::from_secs(24 * 60 * 60);
        std::thread::spawn(move || {
            pty_ipc::serve(&earlier, "earlier", OUTLASTS_THE_TESTS).unwrap();
        });
        let events: EventSink = Arc::new(|_| {});
        let deadline = Instant::now() + Duration::from_secs(30);
        while attach(&endpoints[1], &events).is_err() {
            assert!(
                Instant::now() < deadline,
                "the stand-in daemon never listened"
            );
            std::thread::sleep(START_POLL);
        }

        let (found, client) = connect_or_start(
            &endpoints,
            &dir.path().join("daemon.log"),
            &dir.path().join("spool"),
            &events,
        )
        .unwrap();
        assert_eq!(found, endpoints[1]);
        assert_eq!(client.daemon_info().version, "earlier");
        let Endpoint::Path(now) = &endpoints[0] else {
            unreachable!()
        };
        assert!(!now.exists(), "a second daemon was started");
    }

    /// `spawn_daemon` scrubs `YARDSORT_COORDINATOR`, `YARDSORT_COORDINATOR_CONFIRM_WAIT`,
    /// `YARDSORT_CONFIG_DIR` and `SWITCHYARD_CONFIG_DIR` before the process exists. On Windows
    /// every later terminal inherits that environment. A detached daemon cannot be started from
    /// every Windows runner, so this asks a normal child with the same scrub. `cleaned`, which
    /// is what an agent is handed directly, is covered by
    /// `the_floor_managers_marker_does_not_reach_a_child`.
    #[test]
    fn a_daemon_is_not_handed_the_floor_managers_marker_or_settings_directory() {
        let dir = tempfile::tempdir().unwrap();
        let seen = dir.path().join("seen.txt");
        let mut command = child_that_prints_the_marker(&seen);
        command
            .env(crate::coordinator::ENV, "1")
            .env(crate::coordinator::CONFIRM_WAIT_ENV, "2000")
            .env(crate::paths::CONFIG_DIR_ENV[0], "leaked-config")
            .env(crate::paths::CONFIG_DIR_ENV[1], "leaked-old-config")
            .env("YARDSORT_KEEP", "kept");
        scrub_coordinator_env(&mut command);
        let status = command.status().expect("the child should run");
        assert!(status.success(), "{status}");
        let text = std::fs::read_to_string(&seen).unwrap();
        let lines: Vec<String> = text.lines().map(|line| line.to_ascii_uppercase()).collect();
        for name in [
            crate::coordinator::ENV,
            crate::coordinator::CONFIRM_WAIT_ENV,
            crate::paths::CONFIG_DIR_ENV[0],
            crate::paths::CONFIG_DIR_ENV[1],
        ] {
            let prefix = format!("{name}=");
            assert!(
                !lines.iter().any(|line| line.starts_with(&prefix)),
                "{name} reached the child:\n{text}"
            );
        }
        assert!(
            lines.iter().any(|line| line == "YARDSORT_KEEP=KEPT"),
            "the child did not keep the variable it was given:\n{text}"
        );
    }

    /// Prints the whole environment. `env` on Unix, `set` on Windows: both write `NAME=value`.
    fn child_that_prints_the_marker(seen: &Path) -> std::process::Command {
        let output = std::fs::File::create(seen).unwrap();
        let mut command = if cfg!(windows) {
            let mut command = std::process::Command::new("cmd.exe");
            command.args(["/D", "/C", "set"]);
            command
        } else {
            let mut command = std::process::Command::new("sh");
            command.args(["-c", "env"]);
            command
        };
        command.stdout(output);
        command
    }

    /// The log is replaced, not appended to, so a data directory cannot fill up with old runs.
    #[test]
    fn each_daemon_starts_its_log_afresh() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs").join("daemon.log");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "from a previous run").unwrap();

        let handles = log_file(&path).expect("a log in a writable directory");
        drop(handles);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
    }
}
