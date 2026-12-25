//! This window's keeper: the process that keeps the computer reachable, and its schedules, triggers
//! and runs going, once the window is gone ([`remote_host::keeper`]). Started once there is something for it to keep, and by the copy that
//! has the profile only, since the profile's lock is what it waits for.

use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use tauri::{AppHandle, Manager};

use crate::one_copy;
use crate::state::AppState;

static KEEPER: Mutex<Option<Child>> = Mutex::new(None);

/// None is to be started: the program it would run is being replaced, or a new copy takes over. A run
/// that ends meanwhile would otherwise start one.
static STOOD_DOWN: AtomicBool = AtomicBool::new(false);

/// Whether one is started at login, as this window last left it.
static AT_LOGIN: Mutex<Option<bool>> = Mutex::new(None);

/// What a keeper would do here with the window closed, as the settings and the profile are now.
#[derive(Clone, Copy)]
struct Reasons {
    /// The account's devices reach this computer.
    devices: bool,
    /// Something fires by itself.
    fires: bool,
    /// That, or a run is under way.
    work: bool,
}

/// `None` while it cannot be known.
fn reasons(state: &AppState) -> Option<Reasons> {
    if state.settings.problem().is_some() {
        // What was chosen is not known: a keeper would not stand in, and nothing is undone.
        return None;
    }
    let settings = state.settings.get();
    let shared = state.store.remote_host().ok()?.is_some();
    let runs = settings.general.runs_when_closed();
    Some(Reasons {
        devices: shared && settings.remote.stays_reachable(),
        fires: runs && state.store.fires_by_itself().ok()?,
        work: runs && state.store.has_work().ok()?,
    })
}

/// Have a keeper stand in for this window, from now on and from login, or not: as the settings say,
/// and only while the account's devices may use this computer or it has work of its own. Called as
/// either changes, and at start.
pub fn settle(app: &AppHandle) {
    // Without a daemon the terminals go with the window, for this one run.
    if !one_copy::has_the_profile(app) || !remote_host::keeper::possible() {
        return;
    }
    let Some(now) = reasons(&app.state::<AppState>()) else {
        return;
    };
    at_login(app, now, true);
    if now.devices || now.work {
        start(app);
    } else {
        stop();
    }
}

/// A schedule, a trigger or a run changed: have a keeper if there is work for one now. One that is
/// there stays when the work is done, since more may come: it looks for itself once the window goes.
/// Called as this window closes too, for what changed a moment ago.
pub fn work_changed(app: &AppHandle) {
    if !one_copy::has_the_profile(app) || !remote_host::keeper::possible() {
        return;
    }
    let Some(now) = reasons(&app.state::<AppState>()) else {
        return;
    };
    at_login(app, now, false);
    if now.work {
        start(app);
    }
}

/// A run under way alone starts nothing at login: with the agents it had gone, it waits for its
/// person.
fn at_login(app: &AppHandle, now: Reasons, again: bool) {
    let wanted = now.devices || now.fires;
    let mut is = AT_LOGIN.lock().unwrap_or_else(PoisonError::into_inner);
    if again || *is != Some(wanted) {
        crate::at_login::set(app, wanted);
        *is = Some(wanted);
    }
}

/// What goes on once this window is gone: that devices reach this computer, and that its work is
/// carried out.
pub fn goes_on(state: &AppState) -> (bool, bool) {
    let waiting = KEEPER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .is_some_and(|child| matches!(child.try_wait(), Ok(None)));
    match reasons(state) {
        Some(now) if waiting => (now.devices, now.work),
        _ => (false, false),
    }
}

/// Have a keeper waiting for this window to go. One that is there already is left alone.
fn start(app: &AppHandle) {
    if !one_copy::has_the_profile(app) || !remote_host::keeper::possible() {
        return;
    }
    let mut keeper = KEEPER.lock().unwrap_or_else(PoisonError::into_inner);
    if STOOD_DOWN.load(Ordering::SeqCst) {
        return;
    }
    let waiting = keeper
        .as_mut()
        .is_some_and(|child| matches!(child.try_wait(), Ok(None)));
    if waiting {
        return;
    }
    let state = app.state::<AppState>();
    match remote_host::keeper::spawn(&state.data_dir, state.settings.path()) {
        Ok(child) => *keeper = Some(child),
        // This computer is then offline with the window closed, and its work waits for the next one.
        Err(error) => eprintln!("nothing will stand in for this window: {error}"),
    }
}

/// End this window's keeper and start no other: an update replaces the program it runs, or a new copy
/// is about to have the profile. Whether there was one.
pub fn stand_down() -> bool {
    // Under the lock, so that one being started is there to be stopped.
    let mut keeper = KEEPER.lock().unwrap_or_else(PoisonError::into_inner);
    STOOD_DOWN.store(true, Ordering::SeqCst);
    end(&mut keeper)
}

/// This window carries on after all, and `kept` says whether it had a keeper.
pub fn stand_by_again(app: &AppHandle, kept: bool) {
    STOOD_DOWN.store(false, Ordering::SeqCst);
    if kept {
        start(app);
    }
}

fn stop() {
    end(&mut KEEPER.lock().unwrap_or_else(PoisonError::into_inner));
}

fn end(keeper: &mut Option<Child>) -> bool {
    let Some(mut child) = keeper.take() else {
        return false;
    };
    // It is only waiting: it has nothing open, and nothing to put down.
    let _ = child.kill();
    let _ = child.wait();
    true
}

/// Notifications handed over and not shown yet, and when the last one was shown.
static TO_SHOW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static LAST_SHOWN: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// How long a notification is given to be shown before its process ends.
const SHOWN_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

/// How long one stays there to be read. On Linux some desktops take a notification away with the
/// process that showed it.
#[cfg(all(unix, not(target_os = "macos")))]
const LEFT_FOR: std::time::Duration = std::time::Duration::from_secs(10 * 60);
#[cfg(not(all(unix, not(target_os = "macos"))))]
const LEFT_FOR: std::time::Duration = std::time::Duration::ZERO;

/// Before this process ends, with nothing of the profile held any more: let what it said last be
/// shown, and read.
pub fn stay_for_what_was_shown() {
    let asked = std::time::Instant::now();
    while TO_SHOW.load(Ordering::SeqCst) > 0 && asked.elapsed() < SHOWN_WITHIN {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let last = *LAST_SHOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(shown) = last {
        std::thread::sleep(LEFT_FOR.saturating_sub(shown.elapsed()));
    }
}

/// Show a desktop notification with no Tauri app to show it through, looking as the app's do. From
/// a thread of its own: whoever has something to say does not wait for the system to show it.
pub fn notifier() -> remote_host::windowless::Notify {
    use std::sync::{mpsc, Arc, Mutex, PoisonError};

    let (say, said) = mpsc::channel::<notify_rust::Notification>();
    let started = std::thread::Builder::new()
        .name("keeper-notifications".into())
        .spawn(move || show_each(&said));
    if let Err(error) = started {
        eprintln!("no notification will be shown: {error}");
    }
    let say = Mutex::new(say);
    Arc::new(move |title, body| {
        let mut notification = notify_rust::Notification::new();
        notification.summary(title).auto_icon();
        if let Some(body) = body {
            notification.body(body);
        }
        #[cfg(windows)]
        if installed() {
            notification.app_id(IDENTIFIER);
        }
        TO_SHOW.fetch_add(1, Ordering::SeqCst);
        say.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(notification)
            .map_err(|_| {
                TO_SHOW.fetch_sub(1, Ordering::SeqCst);
                "Could not show the notification.".to_owned()
            })
    })
}

/// The app's identifier, as `tauri.conf.json` has it: whose notification the system says it is.
#[cfg(any(windows, target_os = "macos", test))]
const IDENTIFIER: &str = "dev.yardsort.app";

/// Windows shows nothing for an identifier it has no installed app for, as a build's is.
#[cfg(windows)]
fn installed() -> bool {
    let exe = std::env::current_exe().unwrap_or_default();
    let mut above = exe.ancestors().skip(1).filter_map(|dir| dir.file_name());
    let profile = above.next();
    let built = profile.is_some_and(|name| name == "debug" || name == "release");
    !(built && above.next().is_some_and(|name| name == "target"))
}

fn show_each(said: &std::sync::mpsc::Receiver<notify_rust::Notification>) {
    #[cfg(target_os = "macos")]
    let _ = notify_rust::set_application(if cfg!(debug_assertions) {
        "com.apple.Terminal"
    } else {
        IDENTIFIER
    });
    // On Linux some desktops take a notification away once the connection that sent it is gone, so
    // the last few are kept. On macOS dropping one is what shows it.
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut kept = std::collections::VecDeque::new();
    for notification in said {
        let outcome = notification.show();
        if outcome.is_ok() {
            *LAST_SHOWN.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(std::time::Instant::now());
        }
        TO_SHOW.fetch_sub(1, Ordering::SeqCst);
        match outcome {
            #[cfg(all(unix, not(target_os = "macos")))]
            Ok(shown) => {
                kept.push_back(shown);
                if kept.len() > 16 {
                    kept.pop_front();
                }
            }
            #[cfg(not(all(unix, not(target_os = "macos"))))]
            Ok(shown) => drop(shown),
            Err(error) => eprintln!("could not show a notification: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    /// Windows and macOS show a notification as this app's, or not at all.
    #[test]
    fn notifications_are_shown_as_the_installed_app() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(config["identifier"], super::IDENTIFIER);
    }
}
