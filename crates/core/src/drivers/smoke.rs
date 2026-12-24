//! Smoke test runs: queued ones are started ([`runner`]) from the workflows' ticks, each in a
//! process of its own, and a thread here watches how they go for whoever shows them. What waits
//! to be typed into a busy agent is tried on the same ticks.

use std::time::Duration;

use super::{Change, Home, Woken, TICK};
use crate::smoke::deliver;
use crate::smoke::progress::{Notice, Progress};
use crate::smoke::runner;

/// How often a run under way is looked at: its output is read as it is written.
const WATCH: Duration = Duration::from_millis(250);

/// Start what is queued, notice what ended, and type what can be typed.
pub(super) fn tick(home: &dyn Home, driver: &runner::Driver) {
    match deliver::deliver_waiting(home.terminals(), home.store()) {
        Ok(over) => {
            for (delivery, failed) in over {
                match (delivery.run_id, failed) {
                    (Some(run_id), failed) => home.changed(Change::TestResultSent {
                        run_id,
                        session_id: delivery.session_id,
                        failed,
                    }),
                    (None, Some(why)) => eprintln!("could not tell an agent: {why}"),
                    (None, None) => {}
                }
            }
        }
        Err(error) => eprintln!("cannot read what waits for agents: {error}"),
    }
    match driver.tick(home.store(), home.data_dir(), &home.env()) {
        Ok(true) => home.changed(Change::TestRuns),
        Ok(false) => {}
        Err(error) => eprintln!("smoke tests: cannot read runs: {}", error.message),
    }
}

/// Say what moved in the runs under way, whoever started them.
pub(super) fn watch(home: &dyn Home, woken: &Woken) {
    let progress = Progress::default();
    while woken.wait(if progress.any_going() { WATCH } else { TICK }) {
        match progress.look(home.store()) {
            Ok(notices) => {
                for notice in notices {
                    home.changed(match notice {
                        Notice::Runs => Change::TestRuns,
                        Notice::Output { run_id, step_id } => {
                            Change::TestOutput { run_id, step_id }
                        }
                    });
                }
            }
            Err(error) => eprintln!("smoke tests: cannot read runs: {}", error.message),
        }
    }
}
