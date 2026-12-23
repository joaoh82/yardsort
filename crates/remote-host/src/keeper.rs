//! The keeper: what keeps this computer reachable while Yardsort's window is closed.
//!
//! It is the app's own executable, started again with [`FLAG`] by the window it stands in for. It
//! sleeps for as long as that window has the profile. When the window closes or crashes, it takes
//! the profile over and serves the account's devices as a host with no window does
//! ([`crate::windowless`]). When a window opens, it lets go and exits. The two take turns with one
//! sign-in, and the profile's lock is what makes sure of it ([`yardsort_core::presence`]). The design
//! is in `docs/design/52-reachable-when-closed.md`.
//!
//! **Each window starts a keeper of its own**, so the profile is never open in an earlier build than
//! the last window's. One left behind by a window before it may still be waiting: `keeper.newest`
//! names the one that is meant, and any other exits as soon as it has its turn.
//!
//! **It takes the profile only for something to do.** With Remote off, or a database a newer
//! Yardsort has upgraded, it exits and changes nothing.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::Duration;

use yardsort_core::presence::{wait_alone, AppLock, Holder};
use yardsort_core::store::{self, Store};
use yardsort_core::{daemon, legacy, one_copy};

use crate::account;
use crate::log::note;
use crate::windowless::{Credentials, Place, Windowless};
use crate::Status;

/// Makes the app's executable be the keeper. See [`run_and_exit_if_asked`].
pub const FLAG: &str = "--yardsort-keeper";

/// How long after it could not start serving it tries again.
const TRY_AGAIN: Duration = Duration::from_secs(30);

/// How long closing the link may take before a window that waits is let in all the same.
const LET_GO: Duration = Duration::from_secs(3);

/// Whether this process may have a keeper: its terminals must outlive it.
pub fn possible() -> bool {
    legacy::env_var_os("NO_DAEMON").is_none()
}

/// Start the keeper that takes over when this process, which has the profile, is gone. Any other
/// still waiting is stood down.
pub fn spawn(data_dir: &Path, settings: &Path) -> std::io::Result<Child> {
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let name = format!("{}-{}", std::process::id(), started.as_nanos());
    std::fs::write(newest(data_dir), &name)?;
    let mut command = Command::new(std::env::current_exe()?);
    command.arg(FLAG).arg(data_dir).arg(settings).arg(&name);
    daemon::spawn_detached(&mut command, &data_dir.join("keeper.log"))
}

/// The name of the keeper that is meant to take over, written by the window that started it.
fn newest(data_dir: &Path) -> PathBuf {
    data_dir.join("keeper.newest")
}

/// Run as the keeper and never return, when asked to. Called before anything Tauri does.
///
/// `yardsort --yardsort-keeper <data directory> <settings.toml> <name>`, as [`spawn`] writes it.
/// `credentials` is where the app keeps its sign-in.
pub fn run_and_exit_if_asked(credentials: impl Fn() -> Credentials) {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(FLAG)) {
        return;
    }
    let (Some(data_dir), Some(settings), Some(name)) = (args.next(), args.next(), args.next())
    else {
        eprintln!("{FLAG} is Yardsort's own: it is started by its window");
        std::process::exit(2);
    };
    let data_dir = PathBuf::from(data_dir);
    crate::log::write_to(data_dir.join("remote.log"));
    let place = || Place {
        data_dir: data_dir.clone(),
        settings: PathBuf::from(&settings),
        credentials: credentials(),
    };
    match run(&data_dir, &name.to_string_lossy(), &place) {
        Ok(why) => note(&format!("keeper: {why}")),
        Err(error) => {
            note(&format!("keeper: {error}"));
            std::process::exit(1);
        }
    }
    std::process::exit(0);
}

/// Wait for the profile, serve while there is something to serve, and say why it ended.
fn run(data_dir: &Path, name: &str, place: &dyn Fn() -> Place) -> Result<String, String> {
    let locked = |error: std::io::Error| format!("cannot wait for the profile: {error}");
    // One at a time: the one before, on its way out, still has its last things to put down.
    let _alone = wait_alone(&data_dir.join("keeper.lock")).map_err(locked)?;
    let lock = AppLock::wait_as(data_dir, Holder::Keeper).map_err(locked)?;
    let why = loop {
        if let Some(why) = nothing_to_do(data_dir, name) {
            break why;
        }
        note("keeper: no window is open: keeping this computer reachable");
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let ended = runtime.block_on(serve(data_dir, place()));
        // Not waited for: a request to the server still under way changes nothing here.
        runtime.shutdown_background();
        match ended {
            Ended::Done(why) => break why,
            Ended::Again(why) => note(&format!("keeper: starting again: {why}")),
        }
    };
    drop(lock);
    Ok(why)
}

/// Why this keeper should not touch the profile, if it should not.
fn nothing_to_do(data_dir: &Path, name: &str) -> Option<String> {
    if one_copy::asked(data_dir) {
        return Some(OPENING.into());
    }
    if std::fs::read_to_string(newest(data_dir)).is_ok_and(|newest| newest != name) {
        return Some("a later window's keeper takes over".into());
    }
    let database = data_dir.join("yardsort.db");
    if !store::is_ours_to_open(&database) {
        return Some("the database is gone, or a newer Yardsort has upgraded it".into());
    }
    match Store::open(&database).and_then(|store| store.remote_host()) {
        Ok(Some(_)) => None,
        Ok(None) => Some("no other device may use this computer".into()),
        Err(error) => Some(format!("cannot read the profile: {error}")),
    }
}

const OPENING: &str = "a window is opening: it has the profile from here";

enum Ended {
    /// There is no more to do here.
    Done(String),
    /// What it served with is gone. The profile is still this process's.
    Again(String),
}

async fn serve(data_dir: &Path, place: Place) -> Ended {
    let started = tokio::task::spawn_blocking(move || {
        Windowless::start(place, &|said| note(&format!("keeper: {said}")))
    });
    let host = match started.await.map_err(|e| e.to_string()).and_then(|s| s) {
        Ok(host) => host,
        Err(why) => {
            // The daemon would not start, say. The computer is offline until this works, so it is
            // tried again, by whoever has the profile then.
            let until = tokio::time::Instant::now() + TRY_AGAIN;
            while tokio::time::Instant::now() < until {
                if one_copy::asked(data_dir) {
                    return Ended::Done(OPENING.into());
                }
                tokio::time::sleep(one_copy::LOOK_EVERY).await;
            }
            return Ended::Again(why);
        }
    };
    account::connect(&host);
    // What the first device needs, found before it comes: this runs the login shell.
    let warming = Arc::clone(&host);
    tokio::task::spawn_blocking(move || warming.git().is_some());

    let ended = loop {
        if one_copy::asked(data_dir) {
            break Ended::Done(OPENING.into());
        }
        // Stopped with its terminals as the window closed, perhaps: it takes a moment to go, and
        // answered until then.
        let daemon = host.terminals.as_ref().and_then(|t| t.client.as_ref());
        if !daemon.is_some_and(|daemon| daemon.is_connected()) {
            break Ended::Again("the terminal daemon is gone".into());
        }
        match account::link(host.as_ref()) {
            Some(Status::Stopped { why }) => break Ended::Done(why),
            None => break Ended::Done("no other device may use this computer".into()),
            Some(_) => {}
        }
        tokio::time::sleep(one_copy::LOOK_EVERY).await;
    };
    let _ = tokio::time::timeout(LET_GO, account::let_go(host.as_ref())).await;
    ended
}
