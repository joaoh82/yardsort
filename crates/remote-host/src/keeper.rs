//! The keeper: what keeps this computer reachable while Yardsort's window is closed, and carries out
//! its workflow runs, smoke tests, schedules and triggers meanwhile.
//!
//! It is the app's own executable, started again with [`FLAG`] by the window it stands in for. It
//! sleeps for as long as that window has the profile. When the window closes or crashes, it takes
//! the profile over and serves the account's devices as a host with no window does
//! ([`crate::windowless`]). When a window opens, it lets go and exits. The two take turns with one
//! sign-in, and the profile's lock is what makes sure of it ([`yardsort_core::presence`]). The design
//! is in `docs/design/52-reachable-when-closed.md`, and of the work it does in
//! `docs/design/53-runs-when-closed.md`.
//!
//! **Each window starts a keeper of its own**, so the profile is never open in an earlier build than
//! the last window's. One left behind by a window before it may still be waiting: `keeper.newest`
//! names the one that is meant, and any other exits as soon as it has its turn.
//!
//! **It takes the profile only for something to do.** There are two reasons, each with a switch in
//! Settings: the account's devices may use this computer, or there is work for it, which is a
//! schedule or a trigger that is on, or a run under way. With neither, or a database a newer Yardsort
//! has upgraded, it exits and changes nothing. It goes when the last reason does.
//!
//! **From login it is started by the system**, with [`FLAG`] and nothing else: the entry that says so
//! is the app's (`src-tauri/src/at_login.rs`). It then finds the profile as the app does.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::Duration;

use yardsort_core::presence::{self, wait_alone, AppLock, Holder};
use yardsort_core::settings::SettingsFile;
use yardsort_core::store::{self, Store};
use yardsort_core::{daemon, legacy, one_copy, paths};

use crate::account::{self, LetIn};
use crate::log::note;
use crate::windowless::{Credentials, Driving, Notify, Place, Told, Windowless};
use crate::Status;

/// Makes the app's executable be the keeper. See [`run_and_exit_if_asked`].
pub const FLAG: &str = "--yardsort-keeper";

/// How long after it could not start serving it tries again.
const TRY_AGAIN: Duration = Duration::from_secs(30);

/// How long closing the link may take before a window that waits is let in all the same.
const LET_GO: Duration = Duration::from_secs(3);

/// How long a window that waits is kept from the profile while a workflow, a schedule or a trigger
/// ends the pass it is in. A question to a slow forge can take longer.
const STOP_WITHIN: Duration = Duration::from_secs(5);

/// How long the profile may be unreadable as the window before it goes, and how often it is tried.
const READ_WITHIN: Duration = Duration::from_secs(5);
const READ_EVERY: Duration = Duration::from_millis(200);

/// How often one that is here for the work alone looks whether there is any left.
const LOOK_FOR_WORK_EVERY: Duration = Duration::from_secs(2);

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
/// `yardsort --yardsort-keeper <data directory> <settings.toml> <name>`, as [`spawn`] writes it, or
/// the flag alone, as the system runs it at login. `credentials` is where the app keeps its sign-in,
/// and `notify` shows a desktop notification as the app does. `before_exit` is called once the profile
/// is let go and nothing of it is held any more.
pub fn run_and_exit_if_asked(
    credentials: impl Fn() -> Credentials,
    notify: impl Fn() -> Notify,
    before_exit: impl FnOnce(),
) {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(FLAG)) {
        return;
    }
    let given = (args.next(), args.next(), args.next());
    let (data_dir, settings, name) = match given {
        (Some(data_dir), Some(settings), Some(name)) => (
            PathBuf::from(data_dir),
            PathBuf::from(settings),
            name.to_string_lossy().into_owned(),
        ),
        (None, ..) => match at_login() {
            Some(found) => found,
            None => std::process::exit(0),
        },
        _ => {
            eprintln!("{FLAG} is Yardsort's own: it is started by its window, or at login");
            std::process::exit(2);
        }
    };
    crate::log::write_to(data_dir.join("remote.log"));
    let place = || Place {
        data_dir: data_dir.clone(),
        settings: settings.clone(),
        credentials: credentials(),
    };
    match run(&data_dir, &name, &place, &notify()) {
        Ok(Gone::Whole(why)) => note(&format!("keeper: {why}")),
        Ok(Gone::StillAtWork) => {
            // The profile is another's now, and only the end of this process ends that work.
            note("keeper: a workflow, schedule or trigger was still at work as a window opened");
            std::process::exit(0);
        }
        Err(error) => {
            note(&format!("keeper: {error}"));
            std::process::exit(1);
        }
    }
    before_exit();
    std::process::exit(0);
}

/// The profile, its settings and the name to go by, for a keeper the system started. `None` when
/// there is no profile, or some program has it already: a window starts a keeper of its own.
fn at_login() -> Option<(PathBuf, PathBuf, String)> {
    let data_dir = paths::data_dir()?;
    let settings = paths::config_dir()?.join("settings.toml");
    if !data_dir.join("yardsort.db").is_file() || presence::app_running(&data_dir) {
        return None;
    }
    // As the last window's keeper, until another window names one.
    let name = std::fs::read_to_string(newest(&data_dir)).unwrap_or_default();
    Some((data_dir, settings, name))
}

/// How a keeper came to have no more to do.
enum Gone {
    /// Nothing of it is at work any more, for this reason.
    Whole(String),
    /// A window waited, and a pass would not end.
    StillAtWork,
}

/// Wait for the profile, serve while there is something to serve, and say why it ended.
fn run(
    data_dir: &Path,
    name: &str,
    place: &dyn Fn() -> Place,
    notify: &Notify,
) -> Result<Gone, String> {
    let locked = |error: std::io::Error| format!("cannot wait for the profile: {error}");
    // One at a time: the one before, on its way out, still has its last things to put down.
    let _alone = wait_alone(&data_dir.join("keeper.lock")).map_err(locked)?;
    let lock = AppLock::wait_as(data_dir, Holder::Keeper).map_err(locked)?;
    let say_whether_it_drives = |drives| {
        if let Err(error) = lock.carries_out(drives) {
            note(&format!(
                "keeper: `ys` will not know whether runs start: {error}"
            ));
        }
    };
    // Why there is no link to keep, once the server or the profile has said so.
    let mut unreachable = None;
    let why = loop {
        let place = place();
        let mut here_for = match reasons(data_dir, &place.settings, name, std::thread::sleep) {
            Ok(here_for) => here_for,
            Err(why) => break why,
        };
        if let Some(why) = &unreachable {
            here_for.devices = false;
            if !here_for.work {
                break String::clone(why);
            }
        }
        say_whether_it_drives(here_for.work_allowed);
        note(&format!("keeper: no window is open: {}", here_for.says()));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let ended = runtime.block_on(serve(data_dir, place, notify, here_for));
        // Not waited for: a request to the server still under way changes nothing here.
        runtime.shutdown_background();
        match ended {
            Ended::Done(why) => break why,
            Ended::StillAtWork => return Ok(Gone::StillAtWork),
            Ended::Again(why) => note(&format!("keeper: starting again: {why}")),
            Ended::NothingLeft(why) => {
                // Said first, then looked at once more: what `ys` queued just before is not left.
                say_whether_it_drives(false);
                unreachable = Some(why);
            }
        }
    };
    drop(lock);
    Ok(Gone::Whole(why))
}

/// What a keeper has the profile for.
#[derive(Clone, Copy)]
struct HereFor {
    /// The account's devices reach this computer.
    devices: bool,
    /// Something fires by itself, or a run is under way, and it goes on with the window closed.
    work: bool,
    /// It would: there may be none now, and a device or `ys` can start some.
    work_allowed: bool,
}

impl HereFor {
    fn says(&self) -> &'static str {
        match (self.devices, self.work_allowed) {
            (true, true) => "keeping this computer reachable, and carrying its work out",
            (true, false) => "keeping this computer reachable",
            (false, _) => "carrying its work out",
        }
    }
}

/// Why a keeper does not have the profile's reasons to be here.
enum Not {
    /// It should not touch it.
    Ever(String),
    /// The database or the settings are there and could not be read: which, and what was wrong.
    Yet(String),
}

/// What this keeper is to do with the profile, or why it should not touch it. A database or
/// settings that cannot be read are tried again for [`READ_WITHIN`], with a `pause` between: the
/// window before may still be letting go of its files, and with the keeper gone nobody keeps this
/// computer reachable.
fn reasons(
    data_dir: &Path,
    settings: &Path,
    name: &str,
    mut pause: impl FnMut(Duration),
) -> Result<HereFor, String> {
    let began = std::time::Instant::now();
    let mut said = false;
    loop {
        let why = match reasons_now(data_dir, settings, name) {
            Ok(here_for) => return Ok(here_for),
            Err(Not::Ever(why)) => return Err(why),
            Err(Not::Yet(why)) => why,
        };
        if began.elapsed() >= READ_WITHIN {
            return Err(why);
        }
        if !said {
            note(&format!("keeper: trying again: {why}"));
            said = true;
        }
        pause(READ_EVERY);
    }
}

fn reasons_now(data_dir: &Path, settings: &Path, name: &str) -> Result<HereFor, Not> {
    let never = |why: &str| Err(Not::Ever(why.into()));
    if one_copy::asked(data_dir) {
        return never(OPENING);
    }
    if std::fs::read_to_string(newest(data_dir)).is_ok_and(|newest| newest != name) {
        return never("a later window's keeper takes over");
    }
    let database = data_dir.join("yardsort.db");
    let unreadable =
        |error: store::StoreError| Not::Yet(format!("cannot read the profile: {error}"));
    if let Some(why) = store::why_not_ours(&database).map_err(unreadable)? {
        return never(&why);
    }
    let settings = SettingsFile::load(settings.to_owned());
    if let Some(problem) = settings.problem() {
        // It may say not to, so never with the defaults instead.
        return Err(Not::Yet(format!("not without its settings: {problem}")));
    }
    let settings = settings.get();
    let store = Store::open(&database).map_err(unreadable)?;
    let shared = store.remote_host().map_err(unreadable)?.is_some();
    let work_allowed = settings.general.runs_when_closed();
    let here_for = HereFor {
        devices: shared && settings.remote.stays_reachable(),
        work: work_allowed && store.has_work().map_err(unreadable)?,
        work_allowed,
    };
    if here_for.devices || here_for.work {
        return Ok(here_for);
    }
    let unreachable = if shared {
        "this computer is not to stay reachable with Yardsort closed"
    } else {
        "no other device may use this computer"
    };
    never(&format!("{unreachable}, and it has no work to carry out"))
}

const OPENING: &str = "a window is opening: it has the profile from here";

enum Ended {
    /// There is no more to do here.
    Done(String),
    /// What it served with is gone. The profile is still this process's.
    Again(String),
    /// No device may reach it, for this reason, and there was no work a moment ago.
    NothingLeft(String),
    /// A window waits, and a pass under way has not ended.
    StillAtWork,
}

async fn serve(data_dir: &Path, place: Place, notify: &Notify, here_for: HereFor) -> Ended {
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
    let mut told = host.asking();
    let driving = here_for
        .work_allowed
        .then(|| host.drive(Arc::clone(notify)));
    // Why no device reaches it, when none does.
    let mut unreachable = None;
    if here_for.devices {
        account::connect(&host);
    } else {
        unreachable = Some("this computer's work is done".to_owned());
    }
    let mut looked = None;
    // What the first device needs, found before it comes: this runs the login shell.
    let warming = Arc::clone(&host);
    tokio::task::spawn_blocking(move || warming.git().is_some());

    let ended = loop {
        keep_let_in(data_dir, &mut told);
        if one_copy::asked(data_dir) {
            break Ended::Done(OPENING.into());
        }
        // Stopped with its terminals as the window closed, perhaps: it takes a moment to go, and
        // answered until then.
        let daemon = host.terminals.as_ref().and_then(|t| t.client.as_ref());
        if !daemon.is_some_and(|daemon| daemon.is_connected()) {
            break Ended::Again("the terminal daemon is gone".into());
        }
        if unreachable.is_none() {
            unreachable = match account::link(host.as_ref()) {
                Some(Status::Stopped { why }) => Some(why),
                None => Some("no other device may use this computer".into()),
                Some(_) => None,
            };
        }
        if let Some(why) = &unreachable {
            let now = tokio::time::Instant::now();
            if looked.is_none_or(|last| now - last >= LOOK_FOR_WORK_EVERY) {
                looked = Some(now);
                // One that cannot be read is looked at again: a run may be under way.
                if !here_for.work_allowed || matches!(host.store.has_work(), Ok(false)) {
                    break Ended::NothingLeft(why.clone());
                }
            }
        }
        tokio::time::sleep(one_copy::LOOK_EVERY).await;
    };
    // Both at once: a window may be waiting.
    let link = tokio::time::timeout(LET_GO, account::let_go(host.as_ref()));
    let (_, stopped) = tokio::join!(link, stop(data_dir, driving));
    keep_let_in(data_dir, &mut told);
    if stopped {
        ended
    } else {
        Ended::StillAtWork
    }
}

/// Have the pass under way end, for as long as it takes unless a window waits. Whether it ended.
async fn stop(data_dir: &Path, driving: Option<Driving>) -> bool {
    let Some(driving) = driving else {
        return true;
    };
    let stopping = tokio::task::spawn_blocking(move || driving.stop());
    let asked = tokio::time::Instant::now();
    while !stopping.is_finished() {
        if asked.elapsed() >= STOP_WITHIN && one_copy::asked(data_dir) {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    true
}

/// The devices let in while there was no window to say so, a line each, for the next one.
fn let_in_file(data_dir: &Path) -> PathBuf {
    data_dir.join("keeper.let-in")
}

fn keep_let_in(data_dir: &Path, told: &mut tokio::sync::broadcast::Receiver<Told>) {
    use tokio::sync::broadcast::error::TryRecvError;
    loop {
        match told.try_recv() {
            Ok(Told::LetIn(device)) => {
                if let Err(error) = add_let_in(&let_in_file(data_dir), &device) {
                    note(&format!("keeper: the window will not be told: {error}"));
                }
            }
            // It waits at the server, and the window asks for it there.
            Ok(Told::Asked(_)) | Err(TryRecvError::Lagged(_)) => {}
            Err(TryRecvError::Empty | TryRecvError::Closed) => return,
        }
    }
}

fn add_let_in(file: &Path, device: &LetIn) -> std::io::Result<()> {
    use std::io::Write;
    let line = serde_json::json!([device.grant_id, device.device_id, device.device_name]);
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)?;
    writeln!(file, "{line}")
}

/// The devices a keeper let in since this was last asked: a window tells its person of them.
pub fn take_let_in(data_dir: &Path) -> Vec<LetIn> {
    let file = let_in_file(data_dir);
    let Ok(lines) = std::fs::read_to_string(&file) else {
        return Vec::new();
    };
    let _ = std::fs::remove_file(&file);
    lines
        .lines()
        .filter_map(|line| serde_json::from_str::<[String; 3]>(line).ok())
        .map(|[grant_id, device_id, device_name]| LetIn {
            grant_id,
            device_id,
            device_name,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTHING_TO_DO: &str =
        "no other device may use this computer, and it has no work to carry out";

    /// The reasons of a keeper whose database is at first `content`, and what `pause` made of it.
    fn asked_of(content: Option<&str>, pause: impl FnMut(Duration)) -> (String, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        if let Some(content) = content {
            std::fs::write(dir.path().join("yardsort.db"), content).unwrap();
        }
        let settings = dir.path().join("settings.toml");
        let why = reasons(dir.path(), &settings, "mine", pause).err().unwrap();
        (why, dir)
    }

    #[test]
    fn a_database_that_cannot_be_read_for_a_moment_is_tried_again() {
        let whole = tempfile::tempdir().unwrap();
        let whole = whole.path().join("yardsort.db");
        drop(Store::open(&whole).unwrap());
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("yardsort.db");
        std::fs::write(&database, "not a database ".repeat(100)).unwrap();
        let mut pauses = 0;
        let settings = dir.path().join("settings.toml");
        let why = reasons(dir.path(), &settings, "mine", |_| {
            pauses += 1;
            if pauses == 2 {
                std::fs::copy(&whole, &database).unwrap();
            }
        });
        assert_eq!(why.err().as_deref(), Some(NOTHING_TO_DO));
        assert_eq!(pauses, 2);
    }

    #[test]
    fn settings_that_cannot_be_read_for_a_moment_are_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        drop(Store::open(&dir.path().join("yardsort.db")).unwrap());
        let settings = dir.path().join("settings.toml");
        std::fs::write(&settings, "[remote").unwrap();
        let mut pauses = 0;
        let why = reasons(dir.path(), &settings, "mine", |_| {
            pauses += 1;
            if pauses == 2 {
                std::fs::write(&settings, "[remote]\n").unwrap();
            }
        });
        assert_eq!(why.err().as_deref(), Some(NOTHING_TO_DO));
        assert_eq!(pauses, 2);
    }

    #[test]
    fn one_that_stays_unreadable_is_given_up_with_what_was_wrong() {
        let garbage = "not a database ".repeat(100);
        let (why, _dir) = asked_of(Some(&garbage), std::thread::sleep);
        assert!(why.starts_with("cannot read the profile: "), "{why}");
        assert!(why.contains("not a database"), "{why}");
    }

    #[test]
    fn a_database_that_is_gone_is_not_waited_for() {
        let (why, dir) = asked_of(None, |_| panic!("waited"));
        assert!(why.starts_with("the database is gone"), "{why}");
        assert!(!dir.path().join("yardsort.db").exists());
    }

    #[test]
    fn a_window_that_opens_meanwhile_is_not_kept_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let garbage = "not a database ".repeat(100);
        std::fs::write(dir.path().join("yardsort.db"), garbage).unwrap();
        let settings = dir.path().join("settings.toml");
        let why = reasons(dir.path(), &settings, "mine", |_| {
            std::fs::write(one_copy::request(dir.path()), "").unwrap();
        });
        assert_eq!(why.err().as_deref(), Some(OPENING));
    }

    #[test]
    fn devices_let_in_with_no_window_are_told_to_the_next_one_once() {
        let dir = tempfile::tempdir().unwrap();
        let device = |n: u8| LetIn {
            grant_id: format!("g-{n}"),
            device_id: format!("d-{n}"),
            device_name: format!("Ana's \"phone\"\n{n}"),
        };
        assert!(take_let_in(dir.path()).is_empty());
        for n in [1, 2] {
            add_let_in(&let_in_file(dir.path()), &device(n)).unwrap();
        }
        assert_eq!(take_let_in(dir.path()), [device(1), device(2)]);
        assert!(take_let_in(dir.path()).is_empty());
    }
}
