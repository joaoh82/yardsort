//! This window's keeper: the process that keeps the computer reachable once the window is gone
//! ([`remote_host::keeper`]). Started once there is something for it to keep, and by the copy that
//! has the profile only, since the profile's lock is what it waits for.

use std::process::Child;
use std::sync::{Mutex, PoisonError};

use tauri::{AppHandle, Manager};

use crate::one_copy;
use crate::state::AppState;

static KEEPER: Mutex<Option<Child>> = Mutex::new(None);

/// Have a keeper waiting for this window to go. One that is there already is left alone.
pub fn start(app: &AppHandle) {
    if !one_copy::has_the_profile(app) || !remote_host::keeper::possible() {
        return;
    }
    let mut keeper = KEEPER.lock().unwrap_or_else(PoisonError::into_inner);
    let waiting = keeper
        .as_mut()
        .is_some_and(|child| matches!(child.try_wait(), Ok(None)));
    if waiting {
        return;
    }
    let state = app.state::<AppState>();
    match remote_host::keeper::spawn(&state.data_dir, state.settings.path()) {
        Ok(child) => *keeper = Some(child),
        // This computer is then offline with the window closed, and nothing else changes.
        Err(error) => eprintln!("nothing will keep this computer reachable: {error}"),
    }
}

/// End this window's keeper: an update replaces the program it runs, or a new copy is about to
/// have the profile. Whether there was one.
pub fn stop() -> bool {
    let mut keeper = KEEPER.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut child) = keeper.take() else {
        return false;
    };
    // It is only waiting: it has nothing open, and nothing to put down.
    let _ = child.kill();
    let _ = child.wait();
    true
}
