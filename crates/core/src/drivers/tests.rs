//! The threads themselves, on a real profile: what is queued is carried out with nothing but a
//! [`Home`] behind it, and nothing is once they are stopped. The rules each thread follows have
//! their own tests beside them. Nothing here needs a shell, so it runs on every platform.

use std::collections::BTreeMap;
use std::time::Instant;

use chrono::Utc;
use pty_host::PtyHost;

use super::*;
use crate::env::EnvSource;
use crate::schedule::tests::Fx;
use crate::schedule::{ScheduleNotify, ScheduleSpec, ScheduleTarget};
use crate::store::NewCustomEvent;
use crate::trigger::{self, Draft, Filters, TriggerEvent};
use crate::workflow::runs::{queue, Accepting, Request};

const LIMIT: Duration = Duration::from_secs(20);

/// A profile with nobody at a screen, which keeps what it is told.
struct Alone {
    fx: Fx,
    terminals: PtyHost,
    settings: Settings,
    changes: Mutex<Vec<Change>>,
    told: Mutex<Vec<String>>,
}

impl Alone {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            fx: Fx::new(),
            terminals: PtyHost::new(Arc::new(|_| {})),
            settings: Settings::default(),
            changes: Mutex::default(),
            told: Mutex::default(),
        })
    }

    /// Queue the workflow that only tells the person something.
    fn queue(&self) -> String {
        queue(
            &self.fx.store,
            &self.fx.data_dir,
            &Request {
                workflow_id: "ping",
                workspace_id: &self.fx.workspace.id,
                inputs: &BTreeMap::new(),
                requested_by: "cli",
                unattended: false,
                origin_record: None,
                depth: 0,
                event: None,
                tracked: None,
            },
            &Accepting::default(),
        )
        .unwrap()
    }

    fn status(&self, run: &str) -> String {
        self.fx.store.workflow_run(run).unwrap().unwrap().status
    }

    fn heard(&self, change: &Change) -> bool {
        self.changes.lock().unwrap().contains(change)
    }

    /// The runs there have been, whoever asked for them, once one has succeeded.
    fn until_a_run_succeeds(&self) {
        until("a run to succeed", || {
            self.fx
                .store
                .workflow_runs(None, 10)
                .unwrap()
                .iter()
                .any(|run| run.status == "succeeded")
        });
    }
}

impl Home for Alone {
    fn store(&self) -> &Store {
        &self.fx.store
    }

    fn data_dir(&self) -> &Path {
        &self.fx.data_dir
    }

    fn terminals(&self) -> &dyn TerminalHost {
        &self.terminals
    }

    fn env(&self) -> Arc<ShellEnv> {
        Arc::new(ShellEnv {
            vars: std::env::vars().collect(),
            source: EnvSource::Process,
            warning: None,
        })
    }

    fn settings(&self) -> Settings {
        self.settings.clone()
    }

    fn changed(&self, change: Change) {
        self.changes.lock().unwrap().push(change);
    }

    fn notify(&self, title: &str, _: Option<&str>) -> Result<(), String> {
        self.told.lock().unwrap().push(title.to_owned());
        Ok(())
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_queued_run_is_carried_out_and_its_home_is_told() {
    let home = Alone::new();
    let run = home.queue();
    let drivers = Drivers::start(home.clone());

    until("the run", || home.status(&run) == "succeeded");
    drivers.stop();

    assert_eq!(home.told.lock().unwrap().len(), 1, "its one notification");
    assert!(home.heard(&Change::WorkflowRuns));
}

#[test]
fn a_schedule_that_is_due_starts_a_run_and_the_run_is_carried_out() {
    let home = Alone::new();
    // Made a minute ago to run every minute, so its first time has just come.
    let made = Utc::now().with_timezone(&chrono_tz::UTC) - chrono::Duration::seconds(61);
    home.fx.add(
        ScheduleTarget::Workflow,
        &ScheduleSpec::Every { minutes: 1 },
        &made,
    );
    let drivers = Drivers::start(home.clone());

    home.until_a_run_succeeds();
    drivers.stop();

    assert!(home.heard(&Change::Schedules));
}

#[test]
fn a_trigger_hears_its_event_and_its_run_is_carried_out() {
    let home = Alone::new();
    let store = &home.fx.store;
    let workspace = &home.fx.workspace.id;
    let now = crate::store::now_ms();
    trigger::add(
        store,
        &home.fx.data_dir,
        &Accepting::default(),
        &Draft {
            name: None,
            preset: None,
            workspace_id: workspace,
            session_id: None,
            events: &[TriggerEvent::Custom],
            filters: &Filters {
                names: vec!["seeded".into()],
                ..Filters::default()
            },
            target: ScheduleTarget::Workflow,
            target_id: "ping",
            inputs: &BTreeMap::new(),
            quiet_ms: 0,
            cap: trigger::DEFAULT_CAP,
            notify: ScheduleNotify::default(),
        },
        "app",
        now - 1_000,
    )
    .unwrap();
    store
        .add_custom_event(&NewCustomEvent {
            workspace_id: workspace,
            session_id: None,
            run_id: None,
            name: "seeded",
            head: None,
            note: None,
        })
        .unwrap();
    let drivers = Drivers::start(home.clone());

    home.until_a_run_succeeds();
    drivers.stop();

    assert!(home.heard(&Change::Triggers));
}

/// A look at a pull request can end after the last pass of the thread that would have heard of it.
#[test]
fn what_was_found_as_they_stopped_is_gathered_before_they_are_gone() {
    let home = Alone::new();
    let store = &home.fx.store;
    let workspace = &home.fx.workspace.id;
    let now = crate::store::now_ms();
    trigger::add(
        store,
        &home.fx.data_dir,
        &Accepting::default(),
        &Draft {
            name: None,
            preset: None,
            workspace_id: workspace,
            session_id: None,
            events: &[TriggerEvent::PrMerged],
            filters: &Filters::default(),
            target: ScheduleTarget::Workflow,
            target_id: "ping",
            inputs: &BTreeMap::new(),
            quiet_ms: 0,
            cap: trigger::DEFAULT_CAP,
            notify: ScheduleNotify::default(),
        },
        "app",
        now - 1_000,
    )
    .unwrap();
    let first = Drivers::start(home.clone());
    first.tell_to_stop();
    until("its threads to end", || {
        let threads = first.threads.lock().unwrap();
        threads.iter().all(JoinHandle::is_finished)
    });
    first.triggers.found(vec![trigger::fire::Observation {
        event: TriggerEvent::PrMerged,
        workspace_id: workspace.clone(),
        session_id: None,
        terminal: None,
        agent_run: None,
        at: now,
        facts: BTreeMap::from([
            ("url".into(), "https://forge.test/app/pull/7".into()),
            ("number".into(), "7".into()),
        ]),
        depth: 0,
        target_id: None,
        status: None,
        post: None,
        tracked: None,
    }]);
    first.stop();
    assert!(store.workflow_runs(None, 10).unwrap().is_empty());

    let second = Drivers::start(home.clone());
    until("its run", || {
        !store.workflow_runs(None, 10).unwrap().is_empty()
    });
    second.stop();
}

#[test]
fn nothing_is_carried_out_once_they_are_stopped_and_the_next_to_start_takes_it_up() {
    let home = Alone::new();
    let first = Drivers::start(home.clone());
    first.stop();
    let run = home.queue();
    // Two of its ticks, had it still been looking.
    std::thread::sleep(TICK * 2);
    assert_eq!(home.status(&run), "queued");

    let second = Drivers::start(home.clone());
    until("the run", || home.status(&run) == "succeeded");
    second.stop();
    assert_eq!(home.told.lock().unwrap().len(), 1, "done once");
}
