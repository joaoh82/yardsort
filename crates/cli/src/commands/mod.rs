//! One module per noun.

pub mod activity;
pub mod attach;
pub mod doctor;
pub mod event;
pub mod logs;
pub mod memory;
pub mod pr;
pub mod pr_tracked;
pub mod project;
pub mod schedule;
pub mod session;
pub mod sync;
pub mod task;
pub mod test;
pub mod trigger;
pub mod workflow;
pub mod workspace;

use yardsort_core::presence::{self, Holder};

use crate::{Failure, Yardsort};

/// The app carries runs out. Queued with nobody to run it, a run would only sit there, and a host
/// with no screen does not run them yet. `not_running` says what to do when nothing holds the
/// profile.
pub fn someone_carries_it_out(ys: &Yardsort, not_running: &str) -> Result<(), Failure> {
    match presence::holder(&ys.data_dir) {
        Some(Holder::App) => Ok(()),
        Some(Holder::Host) => Err(Failure::new(HEADLESS)),
        // What keeps this computer reachable while the app is closed carries nothing out.
        Some(Holder::Keeper) | None => Err(Failure::new(not_running)),
    }
}

/// Whether what was noted waits for the app to open: nothing has the profile, or only what keeps
/// this computer reachable does.
pub fn nothing_is_open(data_dir: &std::path::Path) -> bool {
    matches!(presence::holder(data_dir), None | Some(Holder::Keeper))
}

pub const HEADLESS: &str = "This host does not run workflows, smoke tests or schedules yet: \
                            yardsort-host is running it, not the app. Nothing was queued.";
