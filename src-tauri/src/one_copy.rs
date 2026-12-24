//! One copy of the app per profile: the rule is the core's ([`yardsort_core::one_copy`]). This is the
//! window's side of it, which a new copy asks for, and what is said when there is none to show.

use tauri::{AppHandle, Manager};

pub use yardsort_core::one_copy::{claim, leaving, staying, Claim, Hold, PATIENCE};

/// What is said when the copy that has the profile does not answer.
pub const STUCK: &str =
    "Yardsort is already open on this profile, and is not answering. Close it, \
                         or end its process if it will not close, then start Yardsort again.";

/// What is said when `yardsort-host serve`, which has no window to show, has the profile.
pub const HEADLESS: &str = "yardsort-host serve is running on this profile. Stop it, then start \
                            Yardsort again: two programs on one profile share a Remote sign-in, \
                            and the server signs this computer out for it.";

/// Answer new copies with the window, until the process ends.
pub fn watch(hold: Hold, app: &AppHandle) {
    let showing = app.clone();
    app.manage(hold.watch(move || show_window(&showing)));
}

/// Whether this copy has the profile. False only where the lock could not be tried.
pub fn has_the_profile(app: &AppHandle) -> bool {
    app.try_state::<std::sync::Arc<Hold>>().is_some()
}

/// False with no window to show, which is for the new copy to say.
fn show_window(app: &AppHandle) -> bool {
    let Some(window) = app.get_webview_window("main") else {
        return false;
    };
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
    true
}
