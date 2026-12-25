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

/// Queued with nobody to carry it out, a run would only sit there. The app does, and so does what
/// stands in for it while its window is closed, and `yardsort-host`. `not_running` says what to do
/// when none is there.
pub fn someone_carries_it_out(ys: &Yardsort, not_running: &str) -> Result<(), Failure> {
    if presence::carried_out(&ys.data_dir) {
        return Ok(());
    }
    Err(match presence::holder(&ys.data_dir) {
        Some(Holder::Host) => Failure::new(EARLIER_HOST),
        _ => Failure::new(not_running),
    })
}

/// Whether what was noted waits for the app to open: nothing that would act on it is running.
pub fn nothing_is_open(data_dir: &std::path::Path) -> bool {
    !presence::carried_out(data_dir)
}

/// Whether this is a computer with no screen, where what waits for a person is answered with
/// `yardsort-host waiting` or from a phone.
pub fn no_screen(ys: &Yardsort) -> bool {
    presence::holder(&ys.data_dir) == Some(Holder::Host)
}

/// Said under anything about when `what` ("Schedules", "Triggers") next fire, when nothing would
/// fire them.
pub fn not_running_note(ys: &Yardsort, what: &str) {
    if presence::carried_out(&ys.data_dir) {
        return;
    }
    sayln!();
    match presence::holder(&ys.data_dir) {
        Some(Holder::Host) => sayln!(
            "The yardsort-host running here is from before it fired {}: bring it up to date.",
            what.to_lowercase()
        ),
        _ => sayln!("Yardsort is not running. {what} fire once it is opened."),
    }
}

const EARLIER_HOST: &str = "The yardsort-host running here is from before it ran workflows, smoke \
                            tests and schedules: bring it up to date. Nothing was queued.";
