//! What carries work out by itself: the threads that move workflow runs and smoke tests on, fire
//! schedules and listen for triggers. The rules are elsewhere — [`crate::workflow::driver`],
//! [`crate::smoke::runner`], [`crate::schedule::fire`], [`crate::trigger::fire`] — and know
//! nothing of time passing; this module owns the threads, when they look, and what they are lent.
//!
//! Whoever holds the profile's lock ([`crate::presence`]) starts them, once: that is what keeps a
//! run from being carried out twice, and a schedule from firing twice. It says who it is through
//! [`Home`]. The app is one, and nothing here knows there is a window. See
//! `docs/design/53-runs-when-closed.md`.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pty_host::{HostEvent, TerminalHost};

use crate::env::ShellEnv;
use crate::git::Git;
use crate::settings::Settings;
use crate::store::Store;

mod look;
mod schedules;
mod smoke;
mod triggers;
mod workflows;

#[cfg(test)]
mod tests;

pub use look::Looking;
pub use triggers::Triggers;
pub use workflows::{approval_code_for, remember_approval_code, Workflows};

/// How often each thread looks when nothing wakes it sooner: queued runs start within this, a
/// timeout is this precise, and a schedule's time is acted on this late at most.
const TICK: Duration = Duration::from_secs(1);

/// Whose work is carried out: a profile that is held, and what only its holder can do.
pub trait Home: Send + Sync {
    fn store(&self) -> &Store;
    /// The profile's folder.
    fn data_dir(&self) -> &Path;
    fn terminals(&self) -> &dyn TerminalHost;
    /// The environment programs are launched in. May block on first use, for the login shell.
    fn env(&self) -> Arc<ShellEnv>;
    /// The settings as they are now.
    fn settings(&self) -> Settings;
    /// Something moved: whoever shows it should look again.
    fn changed(&self, change: Change);
    /// Show the person at this computer a notification.
    fn notify(&self, title: &str, body: Option<&str>) -> Result<(), String>;
}

/// What moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// A workflow run was queued, moved on or ended.
    WorkflowRuns,
    /// A file in the user's workflows folder changed.
    WorkflowFiles,
    /// A workflow started an agent in a workspace.
    SessionStarted {
        workspace_id: String,
        session_id: String,
    },
    /// A smoke test's run was queued, moved on or ended, or one of its steps was.
    TestRuns,
    /// A smoke test step's output file grew.
    TestOutput { run_id: String, step_id: String },
    /// A run's result that waited for its agent to be quiet was typed into it, or never will be,
    /// and then why.
    TestResultSent {
        run_id: String,
        session_id: String,
        failed: Option<String>,
    },
    /// A schedule changed or fired, or a run one started ended.
    Schedules,
    /// A trigger changed, gathered an event or fired, or a run one started ended.
    Triggers,
}

/// The threads, and the way to each. Dropped, they are told to end; [`Drivers::stop`] waits.
pub struct Drivers {
    pub workflows: Arc<Workflows>,
    pub triggers: Arc<Triggers>,
    home: Arc<dyn Home>,
    schedules: Wake,
    pull_requests: Wake,
    smoke_progress: Wake,
    stopping: Arc<AtomicBool>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Drivers {
    /// Start carrying work out for `home`. Only for whoever holds the profile's lock.
    pub fn start(home: Arc<dyn Home>) -> Self {
        let stopping = Arc::new(AtomicBool::new(false));
        let bell = || {
            let (wake, rung) = mpsc::channel();
            let woken = Woken {
                rung,
                stopping: Arc::clone(&stopping),
            };
            (Wake(Mutex::new(wake)), woken)
        };
        let (runs_wake, runs_woken) = bell();
        let (schedules_wake, schedules_woken) = bell();
        let (triggers_wake, triggers_woken) = bell();
        let (pulls_wake, pulls_woken) = bell();
        let (progress_wake, progress_woken) = bell();
        let drivers = Self {
            workflows: Arc::new(Workflows::new(runs_wake)),
            triggers: Arc::new(Triggers::new(triggers_wake)),
            home: home.clone(),
            schedules: schedules_wake,
            pull_requests: pulls_wake,
            smoke_progress: progress_wake,
            stopping,
            threads: Mutex::new(Vec::new()),
        };

        // Smoke test runs are started from the workflows' own ticks.
        let (at, runs) = (home.clone(), drivers.workflows.clone());
        drivers.spawn("workflows", move || {
            workflows::drive(&at, &runs, &runs_woken)
        });
        let at = home.clone();
        drivers.spawn("smoke-progress", move || {
            smoke::watch(&*at, &progress_woken)
        });
        let (at, runs) = (home.clone(), drivers.workflows.clone());
        drivers.spawn("schedules", move || {
            schedules::look(&*at, &runs, &schedules_woken)
        });
        let (at, runs, listener) = (
            home.clone(),
            drivers.workflows.clone(),
            drivers.triggers.clone(),
        );
        drivers.spawn("triggers", move || {
            triggers::look(&*at, &runs, &listener, &triggers_woken)
        });
        let listener = drivers.triggers.clone();
        drivers.spawn("trigger-pull-requests", move || {
            triggers::watch_pull_requests(&*home, &listener, &pulls_woken)
        });
        drivers
    }

    fn spawn(&self, name: &str, work: impl FnOnce() + Send + 'static) {
        match std::thread::Builder::new().name(name.into()).spawn(work) {
            Ok(thread) => self
                .threads
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(thread),
            Err(error) => eprintln!("{name}: cannot start the thread: {error}"),
        }
    }

    /// Every host event passes through here, once the session's record is settled: a workflow
    /// waits for an agent to settle, and a trigger listens for one that finished its turn.
    pub fn observe(&self, event: &HostEvent) {
        self.workflows.observe(event);
        self.triggers.observe(event);
    }

    /// Look at the schedules now rather than at the next tick.
    pub fn wake_schedules(&self) {
        self.schedules.wake();
    }

    fn tell_to_stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.workflows.wake();
        self.schedules.wake();
        self.triggers.wake();
        self.pull_requests.wake();
        self.smoke_progress.wake();
    }

    /// Stop looking, and wait for each thread to end the pass it is in, so that whoever has the
    /// profile next finds nothing half done. A smoke test under way goes on in its own process.
    pub fn stop(&self) {
        self.stop_within(Duration::MAX);
    }

    /// [`Drivers::stop`], for a program that cannot wait on a slow forge to end. False when a
    /// thread was still at work after `limit`: it goes on until this process ends.
    pub fn stop_within(&self, limit: Duration) -> bool {
        let asked = Instant::now();
        self.tell_to_stop();
        let threads =
            std::mem::take(&mut *self.threads.lock().unwrap_or_else(PoisonError::into_inner));
        let mut all = true;
        for thread in threads {
            while !thread.is_finished() && asked.elapsed() < limit {
                std::thread::sleep(Duration::from_millis(5));
            }
            if thread.is_finished() {
                let _ = thread.join();
            } else {
                all = false;
            }
        }
        // A look at a pull request can end after the pass that would have heard of it.
        triggers::gather_rest(&*self.home, &self.triggers);
        all
    }
}

impl Drop for Drivers {
    fn drop(&mut self) {
        self.tell_to_stop();
    }
}

/// Has one thread look now.
struct Wake(Mutex<Sender<()>>);

impl Wake {
    fn wake(&self) {
        let _ = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(());
    }
}

/// A thread's own end of its [`Wake`].
struct Woken {
    rung: Receiver<()>,
    stopping: Arc<AtomicBool>,
}

impl Woken {
    /// Wait to be woken, `at_most` this long. False when the thread is to end.
    fn wait(&self, at_most: Duration) -> bool {
        if let Err(RecvTimeoutError::Disconnected) = self.rung.recv_timeout(at_most) {
            return false;
        }
        // One pass answers every wake that arrived meanwhile.
        while self.rung.try_recv().is_ok() {}
        !self.is_to_end()
    }

    /// Whether the thread is to end, for a pass that can take long to ask in the middle of.
    fn is_to_end(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }
}

/// Git as programs here run it, or a line in the log: without it nothing could be started anyway.
fn git(home: &dyn Home, who: &str) -> Option<Git> {
    Git::new(&home.env())
        .map_err(|error| eprintln!("{who}: {error}"))
        .ok()
}

/// A schedule or a trigger queued a run: its driver looks now, and what lists runs is out of date.
fn run_queued(home: &dyn Home, workflows: &Workflows) {
    home.changed(Change::WorkflowRuns);
    home.changed(Change::TestRuns);
    workflows.wake();
}
