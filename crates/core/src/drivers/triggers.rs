//! The triggers' threads. The first hears what happened — agents' turns and exits, done signals,
//! runs that ended — adds it to the triggers listening for it, decides the fires that are due,
//! and tells the person how the runs it started ended. See [`fire`] for the rules and [`sources`]
//! for what is heard.
//!
//! A thread of its own, for the schedules thread's reason: queueing a workflow that works with
//! a pull request asks the forge, and a slow forge must not stall every run in the profile.
//!
//! The watched pull requests — a workspace's own, and those it tracks elsewhere — are looked at
//! by a second thread, once a minute each ([`watch`]): every look is a question to GitHub that may
//! take up to its 20-second limit, and the first thread's one-second tick must not wait for it.
//! What a look finds is handed to the first thread, which is the only one that gathers and decides.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use pty_host::HostEvent;

use super::{git, run_queued, Change as Moved, Home, Looking, Wake, Woken, Workflows, TICK};
use crate::schedule::clock;
use crate::smoke::deliver::{self, Delivery, Tried};
use crate::trigger::fire::Observation;
use crate::trigger::turns::{Change, Turns};
use crate::trigger::{fire, sources, watch};

/// How often the pull request thread checks which watches are due a look. Each is looked at
/// once a minute at most (`watch::LOOK_EVERY_MS`).
const WATCH_TICK: Duration = Duration::from_secs(5);

pub struct Triggers {
    wake: Wake,
    turns: Turns,
    /// What the host said since the last look, with when.
    heard: Mutex<Vec<(Change, i64)>>,
    /// What looks at pull requests found since the last look.
    forge: Mutex<Vec<Observation>>,
    /// **Tell the agent**: what agents are to be told about `ys workspace done`, each once it
    /// is quiet. Tried at every look, which the host's quiet events wake.
    tells: Mutex<Vec<Delivery>>,
}

impl Triggers {
    pub(super) fn new(wake: Wake) -> Self {
        Self {
            wake,
            turns: Turns::default(),
            heard: Mutex::new(Vec::new()),
            forge: Mutex::new(Vec::new()),
            tells: Mutex::new(Vec::new()),
        }
    }

    /// Every host event passes through here. A turn ending, or an agent going back to work, is
    /// a reason to look now.
    pub(super) fn observe(&self, event: &HostEvent) {
        let now = clock::now().timestamp_millis();
        if let Some(change) = self.turns.observe(event, now) {
            self.heard
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((change, now));
            self.wake();
        }
    }

    /// Tell these agents, each once it is quiet.
    pub fn tell(&self, deliveries: Vec<Delivery>) {
        self.tells
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(deliveries);
        self.wake();
    }

    /// Type what can be typed now; keep what waits for a busy agent. An agent that ended, or
    /// that cannot be typed into, is not told.
    fn deliver(&self, host: &dyn pty_host::TerminalHost) {
        let waiting =
            std::mem::take(&mut *self.tells.lock().unwrap_or_else(PoisonError::into_inner));
        let mut kept = Vec::new();
        for delivery in waiting {
            match deliver::try_deliver(host, &delivery) {
                Tried::Delivered => {}
                Tried::NotYet => kept.push(delivery),
                Tried::Gone(why) => eprintln!("triggers: could not tell an agent: {why}"),
            }
        }
        let mut tells = self.tells.lock().unwrap_or_else(PoisonError::into_inner);
        // Anything asked for while this ran goes behind what is still waiting.
        kept.append(&mut tells);
        *tells = kept;
    }

    /// Look now rather than at the next tick.
    pub fn wake(&self) {
        self.wake.wake();
    }
}

/// Look at each watched pull request once a minute, and hand what changed to the trigger
/// thread.
pub(super) fn watch_pull_requests(home: &dyn Home, triggers: &Triggers, woken: &Woken) {
    let store = home.store();
    while woken.wait(WATCH_TICK) {
        let Some(git) = git(home, "triggers") else {
            continue;
        };
        let due = match watch::due(store, clock::now().timestamp_millis()) {
            Ok(due) => due,
            Err(error) => {
                eprintln!("triggers: cannot read the watches: {}", error.message);
                continue;
            }
        };
        for watched in due {
            // The time of this look, not of the tick: a look before it may have taken a while.
            let now = clock::now().timestamp_millis();
            match watch::look_at_watched(store, &Looking::at(home), &git, &watched, now) {
                Ok(seen) if seen.is_empty() => {}
                Ok(seen) => {
                    triggers
                        .forge
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend(seen);
                    triggers.wake();
                }
                Err(error) => eprintln!(
                    "triggers: cannot look at {}'s pull request {}: {}",
                    watched.workspace.name,
                    watched.tracked.as_ref().map_or("", |t| t.url.as_str()),
                    error.message
                ),
            }
        }
    }
}

pub(super) fn look(home: &dyn Home, workflows: &Workflows, triggers: &Triggers, woken: &Woken) {
    let store = home.store();
    // What the list looked like the last time round, so a trigger `ys` added, switched or
    // removed is shown without waiting for one to fire.
    let mut stamp = None;
    while woken.wait(TICK) {
        // Git says what a worktree's HEAD is and whether it is clean. Without git nothing a
        // trigger starts could run anyway.
        let Some(git) = git(home, "triggers") else {
            continue;
        };
        let now = clock::now().timestamp_millis();
        let mut changed = false;
        triggers.deliver(home.terminals());

        let mut seen = Vec::new();
        let heard = std::mem::take(
            &mut *triggers
                .heard
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for (change, at) in heard {
            let result = match change {
                Change::Settled { terminal } => {
                    sources::settled_terminal(store, &git, &terminal, at).map(|found| {
                        seen.extend(found);
                    })
                }
                Change::Busy { terminal } => sources::busy_terminal(store, &terminal).map(|_| ()),
            };
            if let Err(error) = result {
                eprintln!("triggers: cannot read a session: {}", error.message);
            }
        }
        seen.extend(std::mem::take(
            &mut *triggers
                .forge
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        ));
        for read in [
            sources::read_events(store, &triggers.turns, &git),
            sources::read_done(store),
            sources::read_custom(store),
            sources::read_endings(store, now),
        ] {
            match read {
                Ok(found) => seen.extend(found),
                Err(error) => eprintln!("triggers: cannot read what happened: {}", error.message),
            }
        }
        for observation in &seen {
            match fire::observe(store, observation) {
                Ok(gathered) => changed |= gathered > 0,
                Err(error) => eprintln!("triggers: cannot gather an event: {}", error.message),
            }
        }

        match fire::tick(store, home.data_dir(), &Looking::at(home), &git, now) {
            Ok(fired) => {
                changed |= !fired.is_empty();
                for notice in fired.iter().filter_map(|fired| fired.notice.as_ref()) {
                    tell(home, notice);
                }
                if fired.iter().any(|fired| fired.fire.run_id.is_some()) {
                    run_queued(home, workflows);
                }
            }
            Err(error) => eprintln!("triggers: cannot decide fires: {}", error.message),
        }

        match fire::settle(store) {
            Ok(settled) => {
                changed |= settled.changed;
                for notice in &settled.notices {
                    tell(home, notice);
                }
            }
            Err(error) => eprintln!("triggers: cannot read runs: {}", error.message),
        }

        if let Ok(now) = store.triggers_stamp() {
            changed |= stamp.is_some_and(|before| before != now);
            stamp = Some(now);
        }

        if changed {
            home.changed(Moved::Triggers);
        }
    }
}

fn tell(home: &dyn Home, notice: &fire::Notice) {
    if let Err(why) = home.notify(&notice.title, Some(&notice.body)) {
        eprintln!("triggers: {why}");
    }
}
