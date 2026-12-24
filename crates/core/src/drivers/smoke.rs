//! Smoke test runs: queued ones are carried out on threads of their own ([`runner`]), started
//! from the workflows' ticks.

use std::sync::{Arc, Mutex, PoisonError};

use super::{Change, Home};
use crate::smoke::deliver::{try_deliver, Delivery, Tried};
use crate::smoke::runner::{self, Notice};

pub struct SmokeTests {
    driver: runner::Driver,
    /// Results waiting for their agent to be quiet. Tried on every tick, which the host's
    /// quiet and exit events wake.
    pending: Mutex<Vec<Delivery>>,
}

impl SmokeTests {
    pub(super) fn new(home: Arc<dyn Home>) -> Self {
        let notify: runner::Notify = Arc::new(move |notice| {
            home.changed(match notice {
                Notice::Runs => Change::TestRuns,
                Notice::Output { run_id, step_id } => Change::TestOutput { run_id, step_id },
            });
        });
        Self {
            driver: runner::Driver::new(notify),
            pending: Mutex::new(Vec::new()),
        }
    }

    /// Keep a result for the next tick: its agent was busy.
    pub fn later(&self, delivery: Delivery) {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(delivery);
    }

    /// Try every waiting result, and tell of each that went or will never go.
    fn deliver(&self, home: &dyn Home) {
        let waiting =
            std::mem::take(&mut *self.pending.lock().unwrap_or_else(PoisonError::into_inner));
        let mut kept = Vec::new();
        for delivery in waiting {
            let failed = match try_deliver(home.terminals(), &delivery) {
                Tried::Delivered => None,
                Tried::NotYet => {
                    kept.push(delivery);
                    continue;
                }
                Tried::Gone(why) => Some(why),
            };
            home.changed(Change::TestResultSent {
                run_id: delivery.run_id,
                session_id: delivery.session_id,
                failed,
            });
        }
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        // Anything queued while this ran goes behind what is still waiting.
        kept.append(&mut pending);
        *pending = kept;
    }

    /// Start what is queued and notice what ended.
    pub(super) fn tick(&self, home: &dyn Home) {
        self.deliver(home);
        match self.driver.tick(home.store(), home.data_dir(), &home.env()) {
            Ok(true) => home.changed(Change::TestRuns),
            Ok(false) => {}
            Err(error) => eprintln!("smoke tests: cannot read runs: {}", error.message),
        }
    }
}
